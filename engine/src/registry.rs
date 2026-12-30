use serde::{Deserialize, Serialize};
use std::sync::LazyLock;
use utoipa::ToSchema;

#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct LoginPolicy {
    pub url: String,
    pub required: Vec<String>,
    pub optional: Vec<String>,
}
#[derive(Clone, Debug, Deserialize, Serialize, ToSchema)]
pub struct SourceDescriptor {
    pub cookie_host: String,
    pub login: Option<LoginPolicy>,
    pub id: String,
    pub identifier_types: Vec<String>,
    pub fields: Vec<String>,
    pub cleaning: Vec<String>,
    pub extra_requests: bool,
    pub probe: String,
    pub acceptance: String,
}
#[derive(Deserialize)]
struct Registry {
    format_version: u32,
    sources: Vec<SourceDescriptor>,
}
static REGISTRY: LazyLock<Registry> = LazyLock::new(|| {
    let registry: Registry = serde_json::from_str(include_str!("../../contracts/sources.json"))
        .expect("embedded source registry");
    assert_eq!(registry.format_version, 1);
    registry
});
pub fn sources() -> &'static [SourceDescriptor] {
    &REGISTRY.sources
}
pub fn route(
    source: &str,
    identity: &crate::identifier::Identification,
) -> Option<crate::identifier::Identification> {
    use crate::identifier::IdentifierKind;
    let descriptor = sources().iter().find(|item| item.id == source)?;
    let kind = serde_json::to_value(&identity.kind).ok()?;
    if descriptor
        .identifier_types
        .iter()
        .any(|value| Some(value.as_str()) == kind.as_str())
    {
        return Some(identity.clone());
    }
    if identity.kind == IdentifierKind::Cid
        && descriptor.identifier_types.iter().any(|s| s == "normal")
    {
        let mut fallback = identity.clone();
        fallback.canonical = identity.dvd_ids.first()?.clone();
        fallback.kind = IdentifierKind::Normal;
        return Some(fallback);
    }
    None
}
pub static SOURCE_IDS: LazyLock<Vec<&'static str>> =
    LazyLock::new(|| sources().iter().map(|s| s.id.as_str()).collect());
