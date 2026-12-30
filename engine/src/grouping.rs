use crate::{
    App, db,
    error::{Error, Result},
    model::*,
    scan,
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::collections::{BTreeMap, HashSet};
use utoipa::ToSchema;

#[derive(Deserialize, Serialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FileAssignment {
    pub file_id: String,
    /// Group 0 preserves the existing UUID. Null excludes a file without deleting it.
    pub group: Option<u32>,
    pub disc: Option<i64>,
    pub language: Option<String>,
}
#[derive(Deserialize, Serialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct GroupRepair {
    pub revision: i64,
    pub files: Vec<FileAssignment>,
}

pub async fn repair(app: &App, media_id: &str, body: GroupRepair) -> Result<Vec<Media>> {
    if body.files.is_empty() || body.files.len() > 1000 {
        return Err(Error::bad("文件分组数量无效"));
    }
    let _guard = app.executions.lock(media_id).await;
    let (_, settings) = db::settings(&app.db).await?;
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let media: Media = sqlx::query_as("SELECT * FROM media WHERE id=?")
        .bind(media_id)
        .fetch_one(&mut *tx)
        .await?;
    if media.revision != body.revision {
        return Err(Error::conflict("媒体版本已变化"));
    }
    let busy: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM plans WHERE media_id=? AND status IN ('executing','needs_attention')",
    )
    .bind(media_id)
    .fetch_one(&mut *tx)
    .await?;
    if busy > 0 {
        return Err(Error::conflict("存在未完成整理，不能修改文件分组"));
    }
    let files: Vec<MediaFile> = sqlx::query_as("SELECT * FROM files WHERE media_id=?")
        .bind(media_id)
        .fetch_all(&mut *tx)
        .await?;
    let mut assigned = HashSet::new();
    let mut groups: BTreeMap<u32, Vec<MediaFile>> = BTreeMap::new();
    for assignment in &body.files {
        if !assigned.insert(&assignment.file_id) {
            return Err(Error::bad("文件不能重复分配"));
        }
        let Some(file) = files.iter().find(|f| f.id == assignment.file_id) else {
            return Err(Error::bad("文件不属于此条目"));
        };
        if assignment.disc.is_some_and(|d| !(0..=999).contains(&d))
            || assignment.language.as_ref().is_some_and(|l| {
                l.len() > 16 || !l.chars().all(|c| c.is_ascii_alphanumeric() || c == '-')
            })
        {
            return Err(Error::bad("片号或语言无效"));
        }
        if let Some(group) = assignment.group {
            if group > 999 {
                return Err(Error::bad("分组编号无效"));
            }
            let mut file = file.clone();
            file.disc = assignment.disc;
            file.language = assignment.language.clone();
            file.grouping_locked = true;
            groups.entry(group).or_default().push(file);
        }
    }
    if assigned.len() != files.len() || !groups.contains_key(&0) {
        return Err(Error::bad("必须逐一分配全部文件，并保留第 0 组"));
    }
    let matcher = crate::suffix::Matcher::new(&settings.suffix);
    for files in groups.values() {
        if let Some(issue) = scan::group_version_issue(files, &matcher) {
            return Err(Error::bad(issue));
        }
        if !files.iter().any(|f| f.kind == "video") {
            return Err(Error::bad("每组必须关联至少一个视频"));
        }
        if let Some(error) =
            scan::sequence_issue(files.iter().filter(|f| f.kind == "video").map(|f| f.disc))
        {
            return Err(Error::bad(error));
        }
    }
    let mut ids = Vec::new();
    for (group, files) in groups {
        let target = if group == 0 {
            media_id.to_string()
        } else {
            id()
        };
        if group != 0 {
            sqlx::query("INSERT INTO media(id,library_id,identifier,group_key,metadata,reviewed,origins,identification,grouping_state) SELECT ?,library_id,identifier,?,metadata,reviewed,origins,identification,'ready' FROM media WHERE id=?")
                .bind(&target).bind(format!("manual:{target}")).bind(media_id).execute(&mut *tx).await?;
        }
        for file in files {
            sqlx::query(
                "UPDATE files SET media_id=?,disc=?,language=?,grouping_locked=1 WHERE id=?",
            )
            .bind(&target)
            .bind(file.disc)
            .bind(file.language)
            .bind(&file.id)
            .execute(&mut *tx)
            .await?;
        }
        sqlx::query("UPDATE media SET revision=revision+1,grouping_state=CASE WHEN identifier='' THEN 'needs_review' ELSE 'ready' END WHERE id=?")
            .bind(&target).execute(&mut *tx).await?;
        db::event(
            &mut tx,
            None,
            "media.grouping_updated",
            json!({"media_id":target,"original_media_id":media_id}),
        )
        .await?;
        ids.push(target);
    }
    for assignment in body.files.into_iter().filter(|a| a.group.is_none()) {
        sqlx::query("UPDATE files SET presence='excluded',grouping_locked=1 WHERE id=?")
            .bind(assignment.file_id)
            .execute(&mut *tx)
            .await?;
    }
    tx.commit().await?;
    let mut result = Vec::new();
    for id in ids {
        result.push(db::media(&app.db, &id).await?);
    }
    Ok(result)
}
