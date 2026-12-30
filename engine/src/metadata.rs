use anyhow::ensure;
use serde_json::{Map, Value, json};

pub const FIELDS: &[&str] = &[
    "dvdid",
    "cid",
    "url",
    "plot",
    "cover",
    "big_cover",
    "genre",
    "genre_id",
    "genre_norm",
    "output_tags",
    "score",
    "title",
    "ori_title",
    "magnet",
    "serial",
    "actress",
    "actress_pics",
    "director",
    "duration",
    "producer",
    "publisher",
    "uncensored",
    "publish_date",
    "preview_pics",
    "preview_video",
];

pub fn validate(fields: &Map<String, Value>) -> anyhow::Result<()> {
    for (key, value) in fields {
        ensure!(FIELDS.contains(&key.as_str()), "未知元数据字段: {key}");
        if value.is_null() {
            continue;
        }
        let valid = match key.as_str() {
            "genre" | "genre_id" | "genre_norm" | "output_tags" | "actress" | "magnet"
            | "preview_pics" => value
                .as_array()
                .is_some_and(|a| a.len() <= 1000 && a.iter().all(Value::is_string)),
            "uncensored" => value.is_boolean(),
            "actress_pics" => value
                .as_object()
                .is_some_and(|a| a.len() <= 1000 && a.values().all(Value::is_string)),
            "score" | "duration" => value.is_string() || value.is_number(),
            _ => value.is_string(),
        };
        ensure!(valid, "元数据字段类型无效: {key}");
    }
    Ok(())
}

/// Source order applies to scalar fields. Classification is a stable union;
/// explicit false/zero are values, while null and empty containers are absent.
pub fn merge(
    merged: &mut Map<String, Value>,
    origins: &mut Map<String, Value>,
    source: &str,
    data: &Map<String, Value>,
) {
    for (key, value) in data {
        if !FIELDS.contains(&key.as_str())
            || value.is_null()
            || value == ""
            || value == &json!([])
            || value == &json!({})
        {
            continue;
        }
        if ["genre", "genre_norm"].contains(&key.as_str())
            && let Some(additions) = value.as_array()
        {
            let target = merged.entry(key.clone()).or_insert(json!([]));
            if let Some(values) = target.as_array_mut() {
                for value in additions {
                    if !values.contains(value) {
                        values.push(value.clone());
                    }
                }
            }
            let origin = origins.entry(key.clone()).or_insert(json!([]));
            if let Some(sources) = origin.as_array_mut()
                && !sources.contains(&json!(source))
            {
                sources.push(json!(source));
            }
        } else if !merged.contains_key(key) {
            merged.insert(key.clone(), value.clone());
            origins.insert(key.clone(), json!(source));
        }
    }
}

pub async fn revision(
    tx: &mut sqlx::Transaction<'_, sqlx::Sqlite>,
    id: &str,
    reason: &str,
    job: Option<&str>,
) -> anyhow::Result<()> {
    sqlx::query("INSERT INTO metadata_revisions(media_id,revision,reason,job_id,metadata,reviewed,origins,review_provenance) SELECT id,revision,?,?,metadata,reviewed,origins,review_provenance FROM media WHERE id=?")
        .bind(reason).bind(job).bind(id).execute(&mut **tx).await?;
    Ok(())
}
