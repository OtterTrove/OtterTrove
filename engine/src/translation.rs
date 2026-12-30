use crate::{
    App, db,
    error::{Error, Result},
    metadata,
    model::*,
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use utoipa::ToSchema;

#[derive(Serialize, Deserialize, ToSchema, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TranslationReview {
    pub revision: i64,
    pub translation_id: String,
    pub fields: Vec<String>,
    pub action: String,
    #[serde(default)]
    pub overwrite_manual: bool,
}

pub async fn review(app: &App, id: &str, body: TranslationReview) -> Result<Value> {
    if !["adopt", "revert"].contains(&body.action.as_str())
        || body.fields.is_empty()
        || body
            .fields
            .iter()
            .any(|f| !["title", "plot"].contains(&f.as_str()))
    {
        return Err(Error::bad("翻译审阅操作无效"));
    }
    let mut tx = app.db.begin_with("BEGIN IMMEDIATE").await?;
    let media: Media = sqlx::query_as("SELECT * FROM media WHERE id=?")
        .bind(id)
        .fetch_one(&mut *tx)
        .await?;
    if media.revision != body.revision {
        return Err(Error::conflict("媒体版本已变化"));
    }
    let busy: i64 = sqlx::query_scalar(
        "SELECT count(*) FROM plans WHERE media_id=? AND status IN ('executing','needs_attention')",
    )
    .bind(id)
    .fetch_one(&mut *tx)
    .await?;
    if busy > 0 {
        return Err(Error::conflict("请先接续或作废未完成计划"));
    }
    let preview: Option<sqlx::types::Json<Value>> = sqlx::query_scalar(
        "SELECT value FROM translation_runs WHERE id=? AND media_id=? AND status='succeeded'",
    )
    .bind(&body.translation_id)
    .bind(id)
    .fetch_optional(&mut *tx)
    .await?;
    let preview = preview.ok_or_else(Error::missing)?.0;
    let mut reviewed = media.reviewed.0;
    let fields = reviewed
        .as_object_mut()
        .ok_or_else(|| Error::bad("审阅数据无效"))?;
    let mut provenance = media.review_provenance.0;
    let origins = provenance
        .as_object_mut()
        .ok_or_else(|| Error::bad("审阅来源无效"))?;
    let mut warnings = Vec::new();
    for field in body.fields {
        if body.action == "adopt" {
            let Some(value) = preview["translated"]
                .get(&field)
                .filter(|value| value.is_string())
            else {
                return Err(Error::bad("译文缺少所选字段"));
            };
            let previous = origins.get(&field).cloned().unwrap_or(Value::Null);
            let is_translation = previous["kind"] == "translation";
            if fields.contains_key(&field) && !is_translation && !body.overwrite_manual {
                warnings.push(format!("{field} 为人工字段，未覆盖"));
                continue;
            }
            let before = if is_translation {
                previous["previous"].clone()
            } else {
                fields.get(&field).cloned().unwrap_or(Value::Null)
            };
            let was_locked = if is_translation {
                previous["previous_locked"] == true
            } else {
                fields.contains_key(&field)
            };
            origins.insert(field.clone(),json!({"kind":"translation","translation_id":body.translation_id,"adopted":value,"previous_locked":was_locked,"previous":before}));
            fields.insert(field, value.clone());
        } else {
            let previous = origins.get(&field).cloned().unwrap_or(Value::Null);
            if previous["kind"] != "translation"
                || previous["translation_id"] != body.translation_id
                || fields.get(&field) != Some(&previous["adopted"])
            {
                warnings.push(format!("{field} 已有其他修改，未撤回"));
                continue;
            }
            if previous["previous_locked"] == true {
                fields.insert(field.clone(), previous["previous"].clone());
                origins.insert(field, json!({"kind":"manual"}));
            } else {
                fields.remove(&field);
                origins.remove(&field);
            }
        }
    }
    sqlx::query("UPDATE media SET reviewed=?,review_provenance=?,revision=revision+1 WHERE id=?")
        .bind(reviewed.to_string())
        .bind(provenance.to_string())
        .bind(id)
        .execute(&mut *tx)
        .await?;
    metadata::revision(&mut tx, id, &format!("translation_{}", body.action), None).await?;
    db::event(&mut tx,None,"media.updated",json!({"media_id":id,"translation_id":body.translation_id,"action":body.action,"warnings":warnings})).await?;
    tx.commit().await?;
    Ok(json!({"media":db::media(&app.db,id).await?,"warnings":warnings}))
}
