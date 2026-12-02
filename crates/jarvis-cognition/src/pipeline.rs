//! The pipeline: perceive, ask for clarification when a high-impact request is unclear, retrieve
//! context as untrusted data, plan with the reasoner, execute through the gate, replan within a bound,
//! and verify answers. The reasoner is a trait: the gateway in production, a script in tests.

use crate::perception::{clarification, perceive, Intent};
use crate::plan::{Origin, Plan};
use crate::retrieval::{render_context, retrieve, Passage};
use crate::run::{execute, Report};
use crate::verify::{check, render, Claim};
use jarvis_contracts::{ErrorCode, JarvisError};
use jarvis_core::policy::Gate;
use jarvis_gateway::gateway::{Gateway, Options};
use jarvis_gateway::identity::{system_prompt, with_persona, Identity};
use jarvis_gateway::selfmodel::SelfModel;
use jarvis_gateway::types::GenRequest;
use jarvis_store::Store;
use serde::Deserialize;
use std::collections::BTreeMap;

pub trait Reasoner {
    fn complete(&self, system: &str, prompt: &str) -> Result<String, JarvisError>;
}

pub struct GatewayReasoner<'a>(pub &'a Gateway);

impl Reasoner for GatewayReasoner<'_> {
    fn complete(&self, system: &str, prompt: &str) -> Result<String, JarvisError> {
        let req = with_persona(&GenRequest::text(prompt), system);
        Ok(self
            .0
            .generate(&req, &Options::default(), &mut |_| {})?
            .text)
    }
}

#[derive(Debug)]
pub enum Response {
    /// Nothing was done; the owner is asked to be precise first.
    Clarify(String),
    Acted(Report),
    Answer(String),
    /// The model's output could not be used (invalid plan or answer).
    Unusable(String),
}

pub struct Pipeline<'a> {
    pub reasoner: &'a dyn Reasoner,
    pub store: &'a Store,
    pub gate: &'a Gate,
    pub identity: &'a Identity,
    pub model: &'a SelfModel,
    /// Tool to the verbs that ask for it.
    pub tool_verbs: BTreeMap<String, Vec<String>>,
    pub actor: String,
    pub max_replans: u32,
    pub max_passages: usize,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawClaim {
    text: String,
    #[serde(default)]
    evidence: Vec<String>,
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct RawAnswer {
    claims: Vec<RawClaim>,
}

const PLAN_SCHEMA: &str = r#"Reply with ONLY JSON: {"goal":str,"constraints":[str],"steps":[{"id":str,"tool":str,"resource":str,"depends_on":[str],"alternatives":[{"tool":str,"resource":str}],"verify":{"kind":"succeeded|non_empty|contains","value":str}}]}"#;
const ANSWER_SCHEMA: &str = r#"Reply with ONLY JSON: {"claims":[{"text":str,"evidence":[passage ids]}]}. Cite the passage ids that support each claim; leave evidence empty when you rely on none."#;

impl Pipeline<'_> {
    pub fn handle(&self, owner_text: &str) -> Result<Response, JarvisError> {
        let p = perceive(owner_text, &self.identity.languages);
        if let Some(q) = clarification(&p) {
            return Ok(Response::Clarify(q));
        }
        let passages = retrieve(self.store, owner_text, self.max_passages)?;
        let system = system_prompt(self.identity, self.model, owner_text);
        match &p.intent {
            Intent::Action { .. } => self.act(owner_text, &p, &passages, &system),
            _ => self.answer(owner_text, &p.language, &passages, &system),
        }
    }

    fn act(
        &self,
        owner_text: &str,
        p: &crate::perception::Perception,
        passages: &[Passage],
        system: &str,
    ) -> Result<Response, JarvisError> {
        let origin = Origin {
            owner_text,
            perception: p,
            tool_verbs: &self.tool_verbs,
        };
        let prompt = format!(
            "{}\nOwner request: {owner_text}\n{PLAN_SCHEMA}",
            render_context(passages)
        );
        let raw = self.reasoner.complete(system, &prompt)?;
        let plan = match Plan::from_model(&raw, &origin) {
            Ok(p) => p,
            Err(e) => return Ok(Response::Unusable(e.message)),
        };
        let mut ask_again = |failed: &Plan, r: &Report| -> Option<Plan> {
            let prompt = format!(
                "{}\nOwner request: {owner_text}\nThe previous plan for \"{}\" failed at: {}. Propose a corrected plan.\n{PLAN_SCHEMA}",
                render_context(passages),
                failed.goal,
                r.steps
                    .iter()
                    .filter(|s| matches!(s.status, crate::run::Status::Failed(_)))
                    .map(|s| s.id.as_str())
                    .collect::<Vec<_>>()
                    .join(", ")
            );
            let raw = self.reasoner.complete(system, &prompt).ok()?;
            Plan::from_model(&raw, &origin).ok()
        };
        Ok(Response::Acted(execute(
            &plan,
            self.gate,
            &self.actor,
            self.max_replans,
            &mut ask_again,
        )))
    }

    fn answer(
        &self,
        owner_text: &str,
        language: &str,
        passages: &[Passage],
        system: &str,
    ) -> Result<Response, JarvisError> {
        let prompt = format!(
            "{}\nOwner question: {owner_text}\n{ANSWER_SCHEMA}",
            render_context(passages)
        );
        let raw = self.reasoner.complete(system, &prompt)?;
        let parsed: RawAnswer = match serde_json::from_str(&raw) {
            Ok(a) => a,
            Err(_) => return Ok(Response::Unusable("answer is not valid".into())),
        };
        if parsed.claims.is_empty() || parsed.claims.len() > 32 {
            return Err(JarvisError::new(
                ErrorCode::InvalidArgument,
                "answer has no usable claims",
            ));
        }
        let claims: Vec<Claim> = parsed
            .claims
            .into_iter()
            .map(|c| Claim {
                text: c.text,
                evidence: c.evidence,
            })
            .collect();
        Ok(Response::Answer(render(
            &check(&claims, passages),
            language,
        )))
    }
}
