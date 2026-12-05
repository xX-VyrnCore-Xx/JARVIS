//! The conversation uses the owner's files when they clearly answer the question, locally, and
//! never lets them reach the model path. Real core and database; synthetic files only.

use jarvis_contracts::JarvisError;
use jarvis_core::converse::Responder;
use jarvis_core::policy::Gate;
use jarvis_core::{Core, CoreConfig};
use jarvis_knowledge::Knowledge;
use jarvis_store::Store;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

fn tmp(tag: &str) -> PathBuf {
    let d = std::env::temp_dir().join(format!("jkc-{}-{tag}", std::process::id()));
    let _ = std::fs::remove_dir_all(&d);
    std::fs::create_dir_all(&d).unwrap();
    d
}

fn start(data: &Path) -> Arc<Core> {
    let mut c = CoreConfig::new(data, Path::new(env!("CARGO_BIN_EXE_jarvis-worker")));
    c.hb_interval_ms = 100;
    c.hb_timeout_ms = 1_500;
    c.ready_timeout_ms = 3_000;
    Core::start(c, Gate::default()).unwrap()
}

/// Stands in for the cloud: remembers exactly what it was asked.
struct Recorder(Mutex<Vec<String>>);
impl Responder for Recorder {
    fn respond(&self, text: &str) -> Result<String, JarvisError> {
        self.0.lock().unwrap().push(text.to_string());
        Ok("model answer".into())
    }
}

#[test]
fn files_answer_locally_when_they_clearly_do_and_the_model_path_never_sees_them() {
    let data = tmp("data");
    let docs = tmp("docs");
    std::fs::write(
        docs.join("plan.md"),
        "The quarterly review is led by Marta.\n\nBudget approval deadline is the 15th.",
    )
    .unwrap();
    std::fs::write(
        docs.join("old.md"),
        "The quarterly review deadline is the 1st.",
    )
    .unwrap();
    let core = start(&data);
    let rec = Arc::new(Recorder(Mutex::new(vec![])));
    core.set_responder(rec.clone());
    let p = core.create_project("Talk").unwrap();
    let ask = |t: &str| {
        core.converse(&p, None, t, false).unwrap()["reply"]
            .as_str()
            .unwrap()
            .to_string()
    };

    // Knowledge is off: even a question the files could answer goes to the responder.
    assert_eq!(ask("Who leads the quarterly review"), "model answer");

    core.attach_knowledge(std::slice::from_ref(&docs)).unwrap();
    // Attached but not synced: nothing is indexed, so nothing can answer.
    assert_eq!(ask("Who leads the quarterly review"), "model answer");
    core.knowledge_sync().unwrap();

    // A question the files clearly answer is answered from them, with the source, and the model
    // path is not asked at all.
    let before = rec.0.lock().unwrap().len();
    let r = ask("Who leads the quarterly review");
    assert!(r.starts_with("From your files"), "{r}");
    assert!(r.contains("Marta") && r.contains("plan.md"), "{r}");
    assert!(
        !r.contains(docs.to_str().unwrap()),
        "only file names are shown, not full paths"
    );
    assert_eq!(
        rec.0.lock().unwrap().len(),
        before,
        "the model path was not called"
    );

    // Two sources that disagree are both shown as a disagreement, not resolved.
    let side = Store::open(&data.join("jarvis.db")).unwrap();
    let k = Knowledge::new(&side, std::slice::from_ref(&docs));
    let chunk = |w: &str| k.search(w, 1, 10_000).unwrap().remove(0).chunk_id;
    k.assert_fact(
        "quarterly review",
        "deadline",
        "the 15th",
        1,
        80,
        &chunk("approval"),
    )
    .unwrap();
    k.assert_fact(
        "quarterly review",
        "deadline",
        "the 1st",
        1,
        70,
        &chunk("1st"),
    )
    .unwrap();
    let r = ask("What is the quarterly review deadline");
    assert!(
        r.contains("disagree") && r.contains("the 15th") && r.contains("the 1st"),
        "{r}"
    );

    // A question the files do not answer goes to the model path with only the question: nothing
    // from the files is added to it.
    let q = "What is the weather like in Rome today";
    assert_eq!(ask(q), "model answer");
    let seen = rec.0.lock().unwrap().clone();
    assert_eq!(seen.last().unwrap(), q);
    assert!(seen
        .iter()
        .all(|s| !s.contains("Marta") && !s.contains("plan.md")));
    core.shutdown();
}
