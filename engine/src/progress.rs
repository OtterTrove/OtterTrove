//! Live measurements only. Never contend with a library transaction or write per-file events.
use crate::model::Job;
use serde_json::{Value, json};
use std::{
    collections::BTreeMap,
    sync::{Arc, Mutex},
    time::Instant,
};

#[derive(Clone, Default)]
pub struct Progress(Arc<Mutex<BTreeMap<String, Sample>>>);

struct Sample {
    kind: String,
    detail: Value,
    since: Instant,
    baseline: u64,
    rate: Option<f64>,
}

pub(crate) struct Tracking<'a>(&'a Progress, &'a str);
impl Drop for Tracking<'_> {
    fn drop(&mut self) {
        self.0.0.lock().unwrap().remove(self.1);
    }
}

impl Progress {
    pub(crate) fn track<'a>(&'a self, job: &'a Job) -> Tracking<'a> {
        self.0.lock().unwrap().insert(
            job.id.clone(),
            Sample {
                kind: job.kind.clone(),
                detail: json!({}),
                since: Instant::now(),
                baseline: 0,
                rate: None,
            },
        );
        Tracking(self, &job.id)
    }

    pub(crate) fn count(&self, job: &Job, phase: &str, completed: usize, total: usize) {
        self.update(
            &job.id,
            json!({"phase":phase,"completed":completed,"total":total}),
        );
    }

    pub(crate) fn source(&self, job: &Job, completed: usize, total: usize, name: &str) {
        if let Some(sample) = self.0.lock().unwrap().get_mut(&job.id) {
            sample.detail["source"] = json!(name);
            sample.detail["sources_done"] = json!(completed);
            sample.detail["sources_total"] = json!(total);
        }
    }

    pub(crate) fn update(&self, id: &str, detail: Value) {
        if let Some(sample) = self.0.lock().unwrap().get_mut(id) {
            sample.update(detail, Instant::now());
        }
    }

    pub(crate) fn snapshot(&self) -> BTreeMap<String, Value> {
        self.0
            .lock()
            .unwrap()
            .iter()
            .map(|(id, sample)| {
                let mut detail = sample.detail.clone();
                detail["kind"] = json!(sample.kind);
                if sample.since.elapsed().as_secs() < 3
                    && let Some(rate) = sample.rate
                {
                    detail["rate"] = json!(rate);
                }
                (id.clone(), detail)
            })
            .collect()
    }
}

impl Sample {
    fn update(&mut self, detail: Value, now: Instant) {
        let bytes = detail["bytes"].as_u64();
        let value = bytes.or_else(|| detail["completed"].as_u64()).unwrap_or(0);
        let elapsed = now.duration_since(self.since).as_secs_f64();
        if detail["phase"] != self.detail["phase"]
            || value < self.baseline
            || bytes.is_some() != self.detail["bytes"].is_number()
            || (bytes.is_some()
                && (detail["file"] != self.detail["file"]
                    || detail["completed"] != self.detail["completed"]))
        {
            self.baseline = value;
            self.since = now;
            self.rate = None;
        } else if elapsed >= 0.75 {
            self.rate = Some((value - self.baseline) as f64 / elapsed);
            self.baseline = value;
            self.since = now;
        }
        self.detail = detail;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::Duration;
    #[test]
    fn rate_is_measured_per_phase_and_file() {
        let now = Instant::now();
        let mut sample = Sample {
            kind: "organize".into(),
            detail: json!({}),
            since: now,
            baseline: 0,
            rate: None,
        };
        let report =
            |phase: &str, file: &str, bytes: u64| json!({"phase":phase,"file":file,"bytes":bytes});
        sample.update(report("copy", "a", 0), now);
        sample.update(report("copy", "a", 4096), now + Duration::from_secs(2));
        assert_eq!(sample.rate, Some(2048.0));
        sample.update(report("copy", "a", 4096), now + Duration::from_secs(3));
        assert_eq!(sample.rate, Some(0.0));
        sample.update(report("copy", "b", 8192), now + Duration::from_secs(4));
        assert_eq!(sample.rate, None);
        sample.update(report("verify", "b", 8192), now + Duration::from_secs(5));
        assert_eq!(sample.rate, None);
    }
}
