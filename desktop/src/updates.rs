use crate::release;
use reqwest::Url;
use semver::Version;
use serde::Deserialize;
use std::time::Duration;
use tauri::{AppHandle, Runtime};
use tauri_plugin_updater::{Update, UpdaterExt};

#[cfg(test)]
mod tests;

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
    assets: Vec<Asset>,
}

#[derive(Deserialize)]
struct Asset {
    name: String,
    state: String,
    size: u64,
}

struct Candidate {
    version: Version,
    manifest: Url,
    installer: Url,
}

fn candidate(current: &Version, releases: Vec<GithubRelease>) -> Option<Candidate> {
    let stable = current.pre.is_empty();
    let current = release::precedence(current.clone());
    releases
        .into_iter()
        .filter(|item| !(item.draft || stable && item.prerelease))
        .filter_map(|item| {
            let version = release::parse_tag(&item.tag_name)?;
            if item.tag_name != format!("v{version}")
                || stable && !version.pre.is_empty()
                || release::precedence(version.clone()) <= current
            {
                return None;
            }
            let installer = format!("OtterTrove_{version}_x64-setup.exe");
            for name in ["latest.json", &installer, &format!("{installer}.sig")] {
                if !item
                    .assets
                    .iter()
                    .any(|asset| asset.name == name && asset.state == "uploaded" && asset.size > 0)
                {
                    return None;
                }
            }
            let base = format!(
                "https://github.com/{}/releases/download/{}/",
                release::REPOSITORY,
                item.tag_name
            );
            Some(Candidate {
                version,
                manifest: Url::parse(&format!("{base}latest.json")).ok()?,
                installer: Url::parse(&format!("{base}{installer}")).ok()?,
            })
        })
        .max_by_key(|item| release::precedence(item.version.clone()))
}

fn github_enabled(config: &serde_json::Value) -> bool {
    cfg!(all(windows, target_arch = "x86_64")) && config["githubReleases"] == true
}

pub(super) fn configured(app: &AppHandle) -> bool {
    app.config().plugins.0.get("updater").is_some_and(|config| {
        config["pubkey"]
            .as_str()
            .is_some_and(|key| !key.trim().is_empty())
            && (github_enabled(config)
                || config["endpoints"]
                    .as_array()
                    .is_some_and(|items| !items.is_empty()))
    })
}

async fn github_releases() -> Result<Vec<GithubRelease>, String> {
    let error = |e: reqwest::Error| -> String {
        if e.is_timeout() {
            "连接 GitHub 超时，请重试。".into()
        } else {
            "无法读取 GitHub 发布记录，请稍后重试。".into()
        }
    };
    let mut response = reqwest::Client::builder()
        .user_agent("OtterTrove")
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(error)?
        .get(format!(
            "https://api.github.com/repos/{}/releases?per_page=100",
            release::REPOSITORY
        ))
        .header(reqwest::header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(error)?;
    if response.status() != reqwest::StatusCode::OK {
        return Err(format!(
            "无法读取 GitHub 发布记录（HTTP {}）。",
            response.status()
        ));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(error)? {
        if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err("GitHub 发布记录过大。".into());
        }
        bytes.extend_from_slice(&chunk);
    }
    serde_json::from_slice(&bytes).map_err(|_| "GitHub 发布记录格式无效。".into())
}

async fn check_candidate<R: Runtime>(
    app: &AppHandle<R>,
    selected: Candidate,
) -> Result<Update, String> {
    let update = app
        .updater_builder()
        .timeout(Duration::from_secs(10))
        .endpoints(vec![selected.manifest])
        .map_err(|e| e.to_string())?
        .version_comparator(|current, announced| {
            release::precedence(announced.version) > release::precedence(current)
        })
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())?
        .ok_or("更新清单中的版本无效。")?;
    if update.version != selected.version.to_string() || update.download_url != selected.installer {
        return Err("更新清单与选定的 GitHub 发布不匹配。".into());
    }
    Ok(update)
}

pub(super) async fn available(app: &AppHandle) -> Result<Option<Update>, String> {
    if app
        .config()
        .plugins
        .0
        .get("updater")
        .is_some_and(github_enabled)
    {
        let current = &app.package_info().version;
        let Some(selected) = candidate(current, github_releases().await?) else {
            return Ok(None);
        };
        return check_candidate(app, selected).await.map(Some);
    }
    app.updater_builder()
        .timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())?
        .check()
        .await
        .map_err(|e| e.to_string())
}
