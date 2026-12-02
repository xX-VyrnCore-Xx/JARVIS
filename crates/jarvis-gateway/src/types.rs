//! Provider-neutral request, usage and pricing types (REQ-AI-GATEWAY-001).

use std::collections::BTreeSet;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Role {
    System,
    User,
    Assistant,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Message {
    pub role: Role,
    pub text: String,
}

impl Message {
    pub fn new(role: Role, text: &str) -> Self {
        Self {
            role,
            text: text.into(),
        }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Modality {
    Text,
    Image,
    Audio,
}

/// What a request needs from a provider; the router rejects providers that cannot supply it.
#[derive(Clone, Debug, Default)]
pub struct Needs {
    pub modalities: BTreeSet<Modality>,
    pub tools: bool,
    pub min_context_tokens: u32,
}

#[derive(Clone, Debug)]
pub struct GenRequest {
    pub messages: Vec<Message>,
    pub max_output_tokens: u32,
    pub stream: bool,
    pub needs: Needs,
}

impl GenRequest {
    pub fn text(user: &str) -> Self {
        Self {
            messages: vec![Message::new(Role::User, user)],
            max_output_tokens: 256,
            stream: false,
            needs: Needs::default(),
        }
    }

    pub fn system(&self) -> String {
        self.messages
            .iter()
            .filter(|m| m.role == Role::System)
            .map(|m| m.text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Non-system messages in order.
    pub fn turns(&self) -> Vec<&Message> {
        self.messages
            .iter()
            .filter(|m| m.role != Role::System)
            .collect()
    }

    /// The last user message (what is being asked now).
    pub fn current(&self) -> &str {
        self.messages
            .iter()
            .rev()
            .find(|m| m.role == Role::User)
            .map_or("", |m| m.text.as_str())
    }

    /// Everything before the current message, system excluded.
    pub fn history(&self) -> Vec<&Message> {
        let turns = self.turns();
        let cut = turns
            .iter()
            .rposition(|m| m.role == Role::User)
            .unwrap_or(0);
        turns.into_iter().take(cut).collect()
    }

    /// Rough input size: four characters per token, rounded up. Providers report the real figure.
    pub fn estimated_input_tokens(&self) -> u64 {
        self.messages
            .iter()
            .map(|m| m.text.chars().count() as u64)
            .sum::<u64>()
            .div_ceil(4)
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Usage {
    pub input_tokens: u64,
    pub output_tokens: u64,
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Chunk {
    pub text: String,
    pub usage: Option<Usage>,
    pub finish: Option<String>,
}

/// Money in millionths of a currency unit (no floating point in accounting).
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Money {
    pub micros: u64,
    pub currency: String,
}

/// Price per million tokens, with the currency and the moment it was verified.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Price {
    pub input_micros_per_mtok: u64,
    pub output_micros_per_mtok: u64,
    pub currency: String,
    pub as_of_unix_ms: i64,
}

impl Price {
    pub fn cost(&self, u: &Usage) -> Money {
        // Each product fits in u128, their sum may not: saturate so a hostile or mistaken price or
        // token count can never wrap around to a small cost.
        let micros = (u128::from(u.input_tokens) * u128::from(self.input_micros_per_mtok))
            .saturating_add(u128::from(u.output_tokens) * u128::from(self.output_micros_per_mtok))
            .div_ceil(1_000_000);
        Money {
            micros: u64::try_from(micros).unwrap_or(u64::MAX),
            currency: self.currency.clone(),
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Estimate {
    pub input_tokens: u64,
    pub max_output_tokens: u64,
    /// Worst-case cost; `None` when the provider has no verified price.
    pub max_cost: Option<Money>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn request_views_and_estimates() {
        let r = GenRequest {
            messages: vec![
                Message::new(Role::System, "be brief"),
                Message::new(Role::User, "first"),
                Message::new(Role::Assistant, "reply"),
                Message::new(Role::User, "now?"),
            ],
            max_output_tokens: 10,
            stream: false,
            needs: Needs::default(),
        };
        assert_eq!((r.system().as_str(), r.current()), ("be brief", "now?"));
        assert_eq!(
            r.history()
                .iter()
                .map(|m| m.text.as_str())
                .collect::<Vec<_>>(),
            ["first", "reply"]
        );
        assert_eq!(r.estimated_input_tokens(), (8 + 5 + 5 + 4u64).div_ceil(4));
        assert_eq!(GenRequest::text("hi").history().len(), 0);
    }

    #[test]
    fn price_cost_rounds_up_and_never_overflows() {
        let p = Price {
            input_micros_per_mtok: 3_000_000,
            output_micros_per_mtok: 15_000_000,
            currency: "EUR".into(),
            as_of_unix_ms: 0,
        };
        assert_eq!(
            p.cost(&Usage {
                input_tokens: 1_000_000,
                output_tokens: 0
            })
            .micros,
            3_000_000
        );
        assert_eq!(
            Price {
                input_micros_per_mtok: 1,
                output_micros_per_mtok: 1,
                currency: "EUR".into(),
                as_of_unix_ms: 0
            }
            .cost(&Usage {
                input_tokens: 1,
                output_tokens: 0
            })
            .micros,
            1,
            "a fraction of a micro rounds up"
        );
        let huge = Price {
            input_micros_per_mtok: u64::MAX,
            output_micros_per_mtok: u64::MAX,
            currency: "EUR".into(),
            as_of_unix_ms: 0,
        };
        assert_eq!(
            huge.cost(&Usage {
                input_tokens: u64::MAX,
                output_tokens: u64::MAX
            })
            .micros,
            u64::MAX
        );
    }
}
