//! `grida-fx jobs [--forget <key>]` (spec/store.md §5).
//!
//! The store is the cache of the project found from the working directory. Lists its job records
//! (`Store::jobs`, sorted by key), one line each: `<key>  <state>  <capability> on <route id>,
//! take <take joined by .>`, then the original booked charge, recovery advice and a note where
//! available (spec/store.md §5). Control characters and runs of whitespace in notes are shown
//! as one space. An empty or missing `jobs/` prints nothing. An unreadable record is an error
//! (exit 2) naming `jobs/<key>.json`.
//!
//! `--forget <key>`: the key must be 64 lowercase hex (`not a digest: <key>`, exit 2, checked
//! before the store is touched); no such record: `the cache holds no job <key>` (exit 2); else the
//! record is removed while holding the cache exclusively. A later live run can submit paid work
//! again. A person forgets a job once they have checked the provider's dashboard.

use crate::cli::JobsArgs;
use crate::print::print_line;
use grida_fx_core::Error;
use grida_fx_core::docs::project::Project;
use grida_fx_runtime::store::Store;
use grida_fx_runtime::store::lease::NotLocked;
use grida_fx_runtime::store::records::{JobRecord, JobState};

/// Runs `grida-fx jobs`.
pub fn run(args: &JobsArgs) -> Result<u8, Error> {
    #[cfg(unix)]
    if let Some(session) = crate::attached::current() {
        if args.forget.is_some() {
            return Err(Error::usage(
                "the attached host owns retained provider jobs",
            ));
        }
        return list(&Store::open(&session.cache_dir()));
    }
    if let Some(key) = &args.forget {
        check_key(key)?;
    }
    let cwd = super::planning::working_directory()?;
    let project = Project::find(&cwd)?;
    let store = Store::open(&project.cache_dir());
    grida_fx_runtime::store::lease::set_user(&project.root, &project.cache_dir());
    let Some(key) = &args.forget else {
        return list(&store);
    };
    if store.load_job(key)?.is_none() {
        return Err(Error::usage(format!("the cache holds no job {key}")));
    }
    store.lock_exclusive().map_err(|error| match error {
        NotLocked::Held => Error::usage("the cache is in use. Forget the job after the run ends"),
        NotLocked::Unsupported(error) => Error::io("cache lock", &error),
    })?;
    if store.load_job(key)?.is_none() {
        return Err(Error::usage(format!("the cache holds no job {key}")));
    }
    store.remove_job(key)?;
    print_line(&format!(
        "forgot job {key}. A later live run can submit and pay for new work"
    ));
    Ok(0)
}

fn list(store: &Store) -> Result<u8, Error> {
    for job in store.jobs()? {
        print_line(&job_line(&job));
    }
    Ok(0)
}

/// A job key is a call key: 64 lowercase hex characters (spec/store.md §1).
fn check_key(key: &str) -> Result<(), Error> {
    if grida_fx_core::value::is_digest(key) {
        Ok(())
    } else {
        Err(Error::usage(format!("not a digest: {key}")))
    }
}

/// One job's listing line.
fn job_line(job: &JobRecord) -> String {
    let take = job
        .take
        .iter()
        .map(u32::to_string)
        .collect::<Vec<_>>()
        .join(".");
    let mut line = format!(
        "{}  {}  {} on {}, take {take}",
        job.key,
        job.state.as_str(),
        job.capability,
        job.route.id
    );
    if let Some(charged) = job.charged_usd {
        line.push_str(&format!("  originally booked {}", charged.dollars_2()));
    }
    match job.state {
        JobState::Settled if job.handle.is_some() => {
            line.push_str(
                "  provider task retained for a recovery check. Resume with --live --recover",
            );
        }
        JobState::Recoverable => {
            line.push_str("  resume with --live --recover to retry collection")
        }
        JobState::Unavailable => line.push_str("  original result unavailable"),
        _ => {}
    }
    if let Some(note) = &job.note {
        // One line, whatever the record holds.
        let words: Vec<&str> = note
            .split(|c: char| c.is_whitespace() || c.is_control())
            .filter(|word| !word.is_empty())
            .collect();
        if !words.is_empty() {
            line.push_str("  ");
            line.push_str(&words.join(" "));
        }
    }
    line
}

#[cfg(test)]
mod tests {
    use super::*;
    use grida_fx_runtime::store::records::RouteEntry;
    use serde_json::json;

    #[test]
    fn a_job_line_names_its_call() {
        let job = JobRecord {
            key: "1".repeat(64),
            capability: "video.generate".into(),
            route: RouteEntry {
                id: "vid@acme".into(),
                fingerprint: "f".repeat(64),
            },
            request: json!({"prompt": "a kite"}),
            take: vec![2, 1],
            fresh_id: None,
            state: JobState::Submitting,
            handle: None,
            charged_usd: None,
            note: None,
            diagnostic: None,
        };
        assert_eq!(
            job_line(&job),
            format!(
                "{}  submitting  video.generate on vid@acme, take 2.1",
                "1".repeat(64)
            )
        );
        let settled = JobRecord {
            take: vec![1],
            state: JobState::Settled,
            handle: Some(json!({"job": "j-1"})),
            ..job
        };
        assert!(job_line(&settled).ends_with(
            "  settled  video.generate on vid@acme, take 1  provider task retained for a recovery check. Resume with --live --recover"
        ));
    }

    #[test]
    fn a_job_line_shows_why_a_submit_is_uncertain() {
        let job = JobRecord {
            key: "1".repeat(64),
            capability: "video.generate".into(),
            route: RouteEntry {
                id: "vid@acme".into(),
                fingerprint: "f".repeat(64),
            },
            request: json!({"prompt": "a kite"}),
            take: vec![1],
            fresh_id: None,
            state: JobState::Submitting,
            handle: None,
            charged_usd: None,
            note: Some("fal took the job but returned no handle (request req-7)".into()),
            diagnostic: None,
        };
        assert_eq!(
            job_line(&job),
            format!(
                "{}  submitting  video.generate on vid@acme, take 1  fal took the job but \
                 returned no handle (request req-7)",
                "1".repeat(64)
            )
        );
        let spread = JobRecord {
            note: Some(" two\nlines\u{7}and\t a tab ".into()),
            ..job.clone()
        };
        assert!(job_line(&spread).ends_with("take 1  two lines and a tab"));
        let blank = JobRecord {
            note: Some(" \n ".into()),
            ..job
        };
        assert!(job_line(&blank).ends_with("take 1"));
    }

    #[test]
    fn only_a_digest_can_be_forgotten() {
        assert!(check_key(&"0a".repeat(32)).is_ok());
        for key in ["k0", "../x", &"A".repeat(64), &"0".repeat(63), ""] {
            let error = check_key(key).unwrap_err();
            assert_eq!(error.kind, grida_fx_core::ErrorKind::Usage);
            assert_eq!(error.message, format!("not a digest: {key}"));
        }
    }
}
