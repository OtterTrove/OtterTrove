use super::{NfoRule, xml};
use crate::{
    App, api, db,
    error::{Error, Result},
    library_index as index,
    library_rescrape::{live, nfo_targets, read_nfo, sha},
    model::Settings,
};
use anyhow::{Context, ensure};
use axum::{
    Json,
    extract::{Path as Route, State},
};
use serde::Deserialize;
use serde_json::{Value, json};
use std::{
    collections::HashMap,
    fs,
    io::Write,
    path::{Path, PathBuf},
};
use utoipa::ToSchema;

pub(super) struct Movie {
    _guard: tokio::sync::OwnedMutexGuard<()>,
    pub record: index::Record,
    pub primary: String,
    pub files: Vec<(String, bool)>,
}
impl Movie {
    pub async fn load(app: &App, id: &str, settings: &Settings) -> anyhow::Result<Self> {
        let lock = format!(
            "media-library:{}",
            index::record(app, id)
                .await
                .map_err(|e| anyhow::anyhow!(e.1))?
                .movie
                .library_id
        );
        let guard = app.executions.lock(&lock).await;
        let record = index::record(app, id)
            .await
            .map_err(|e| anyhow::anyhow!(e.1))?;
        let entries = live(app, settings, &record).await?;
        let entry = entries
            .iter()
            .find(|e| e.key == record.movie_key)
            .context("影片分组已变化")?;
        let primary = entry
            .nfo_path
            .as_ref()
            .and_then(|p| p.file_name()?.to_str())
            .unwrap_or_default()
            .to_owned();
        let mut files = if primary.is_empty() {
            vec![]
        } else {
            nfo_targets(Path::new(&record.directory), &record.movie_key, &entries)?
        };
        files.sort_by_key(|(name, _)| name != &primary);
        Ok(Self {
            _guard: guard,
            record,
            primary,
            files,
        })
    }
    fn path(&self, name: &str) -> PathBuf {
        Path::new(&self.record.directory).join(name)
    }
    pub fn read(&self, name: &str) -> anyhow::Result<Vec<u8>> {
        ensure!(
            self.files.iter().any(|(n, blocked)| n == name && !blocked),
            "NFO 归属不明确或文件已变化"
        );
        let root = Path::new(&self.record.root);
        let bytes = read_nfo(root, &self.path(name))?;
        let primary = if name != self.primary {
            read_nfo(root, &self.path(&self.primary)).ok()
        } else {
            None
        };
        crate::library_rescrape::check_existing_nfo(
            &self.record.movie_key,
            primary.as_deref(),
            &bytes,
        )?;
        Ok(bytes)
    }
    pub async fn write(
        &self,
        app: &App,
        settings: &Settings,
        name: &str,
        previous: &[u8],
        bytes: &[u8],
    ) -> anyhow::Result<()> {
        let path = self.path(name);
        let dir = Path::new(&self.record.directory);
        let entries = live(app, settings, &self.record).await?;
        ensure!(
            nfo_targets(dir, &self.record.movie_key, &entries)?
                .iter()
                .any(|(n, blocked)| n == name && !blocked),
            "NFO 归属已变化"
        );
        let perms = fs::symlink_metadata(&path)?.permissions();
        ensure!(!perms.readonly(), "NFO 为只读文件");
        let mut tmp = tempfile::Builder::new()
            .prefix(".ottertrove-nfo-")
            .tempfile_in(dir)?;
        tmp.write_all(bytes)?;
        #[cfg(unix)]
        tmp.as_file().set_permissions(perms)?;
        tmp.as_file().sync_all()?;
        let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
        let blocked:bool=sqlx::query_scalar("SELECT EXISTS(SELECT 1 FROM path_reservations WHERE path_key=?) OR EXISTS(SELECT 1 FROM media_artifacts WHERE path=? AND kind!='nfo')")
            .bind(path.to_string_lossy().to_lowercase()).bind(path.to_string_lossy().as_ref()).fetch_one(&mut *tx).await?;
        ensure!(!blocked, "路径被整理计划预留或属于其他文件");
        ensure!(self.read(name)? == previous, "写入前文件已变化，请重新确认");
        tmp.persist(path)?;
        tx.commit().await?;
        Ok(())
    }
    pub async fn refresh(
        &self,
        app: &App,
        settings: &Settings,
        job: Option<&str>,
        changed: &[(String, String)],
    ) -> anyhow::Result<()> {
        if changed.is_empty() {
            return Ok(());
        }
        let entry = live(app, settings, &self.record)
            .await?
            .into_iter()
            .find(|e| e.key == self.record.movie_key)
            .context("影片分组已变化")?;
        let files: Vec<_> = changed
            .iter()
            .map(|(n, d)| (self.path(n), d.as_str()))
            .collect();
        index::publish_refresh(
            app,
            job,
            &self.record.movie,
            Path::new(&self.record.directory),
            entry,
            false,
            &files,
        )
        .await
    }
}

#[utoipa::path(get,operation_id="get_library_nfo",path="/api/v1/library-movies/{id}/nfo",params(("id"=String,Path)),responses((status=200,body=Object)))]
pub async fn get(State(app): State<App>, Route(id): Route<String>) -> Result<Json<Value>> {
    let (revision, settings) = db::settings(&app.db).await?;
    let movie = Movie::load(&app, &id, &settings).await?;
    let mut files = vec![];
    for (name, _) in &movie.files {
        let item = (|| -> anyhow::Result<Value> {
            let bytes = movie.read(name)?;
            let fields = index::parse_nfo(&index::decode_nfo(&bytes)?)?;
            Ok(json!({"name":name,"digest":sha(&bytes),"fields":fields}))
        })();
        files.push(item.unwrap_or_else(|e| json!({"name":name,"error":e.to_string()})));
    }
    Ok(Json(
        json!({"revision":revision,"rules":settings.nfo_mappings,"files":files,"primary":movie.primary,"directory":movie.record.directory}),
    ))
}

#[derive(Deserialize, ToSchema)]
#[serde(deny_unknown_fields)]
pub struct NfoPatch {
    directory: String,
    primary: String,
    digests: HashMap<String, String>,
    #[schema(value_type=Object)]
    fields: serde_json::Map<String, Value>,
    #[serde(default)]
    origins: Value,
    revision: i64,
    #[serde(default)]
    rules: Vec<NfoRule>,
}
#[utoipa::path(patch,operation_id="patch_library_nfo",path="/api/v1/library-movies/{id}/nfo",params(("id"=String,Path)),request_body=NfoPatch,responses((status=200,body=Object),(status=409,description="文件已变化")))]
pub async fn patch(
    State(app): State<App>,
    Route(id): Route<String>,
    Json(input): Json<NfoPatch>,
) -> Result<Json<Value>> {
    let (_, settings) = db::settings(&app.db).await?;
    let mut changed = vec![];
    let mut failures = vec![];
    if !input.fields.is_empty() {
        let movie = Movie::load(&app, &id, &settings).await?;
        if movie.primary.is_empty()
            || input.primary != movie.primary
            || input.directory != movie.record.directory
            || !input.digests.contains_key(&movie.primary)
        {
            return Err(Error::conflict("主 NFO 已变化，请重新打开编辑器"));
        }
        let mut pending = vec![];
        let main_fields = index::parse_nfo(&index::decode_nfo(&movie.read(&movie.primary)?)?)?;
        for (name, _) in &movie.files {
            let Some(digest) = input.digests.get(name) else {
                continue;
            };
            let bytes = movie.read(name)?;
            if &sha(&bytes) != digest {
                return Err(Error::conflict(format!("{name} 已变化，请重新打开编辑器")));
            }
            let mut origins = input.origins.clone();
            if *name != movie.primary {
                let copy = index::parse_nfo(&index::decode_nfo(&bytes)?)?;
                if let Some(lists) = origins.as_object_mut() {
                    for (key, indices) in lists {
                        let Some(values) = copy[key].as_array() else {
                            continue;
                        };
                        let mut used = std::collections::HashSet::new();
                        for idx in indices
                            .as_array_mut()
                            .ok_or_else(|| Error::bad("列表项对应关系无效"))?
                        {
                            if let Some(i) = idx.as_u64() {
                                let found = values.iter().enumerate().find(|(j, v)| {
                                    **v == main_fields[key][i as usize] && used.insert(*j)
                                });
                                *idx = json!(found.map(|(j, _)| j));
                            }
                        }
                    }
                }
            }
            pending.push((name, xml::edit(&bytes, &input.fields, &origins)?, bytes));
        }
        if pending.len() != input.digests.len() {
            return Err(Error::conflict("关联 NFO 已变化，请重新打开编辑器"));
        }
        for (name, output, original) in pending {
            let Some(bytes) = output else { continue };
            if let Err(error) = movie.write(&app, &settings, name, &original, &bytes).await {
                if *name == movie.primary {
                    return Err(Error::conflict(error.to_string()));
                }
                failures.push(format!("{name}：{error}"));
            } else {
                changed.push((name.clone(), sha(&bytes)))
            }
        }
        if let Err(e) = movie.refresh(&app, &settings, None, &changed).await {
            failures.push(format!("文件已保存，索引更新失败，请刷新媒体库：{e}"))
        }
    }
    let mut rules_error = None;
    if !input.rules.is_empty() {
        let _guard = app.writes.lock().await;
        let (revision, mut settings) = db::settings(&app.db).await?;
        if revision != input.revision {
            rules_error = Some("设置已变化，请重新核对映射".to_string())
        } else {
            for rule in input.rules {
                if let Some(existing) = settings.nfo_mappings.iter_mut().find(|r| r.id == rule.id) {
                    *existing = rule;
                } else {
                    settings.nfo_mappings.push(rule)
                }
            }
            if let Err(e) =
                api::store_settings(&app, &mut api::VersionedSettings { revision, settings }).await
            {
                rules_error = Some(e.1)
            }
        }
    }
    Ok(Json(
        json!({"updated":changed.len(),"failures":failures,"rules_error":rules_error}),
    ))
}
