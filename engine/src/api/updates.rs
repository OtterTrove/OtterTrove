use super::*;
use semver::Version;

#[path = "../../../shared/release.rs"]
mod release;

#[derive(Deserialize)]
struct GithubRelease {
    tag_name: String,
    draft: bool,
    prerelease: bool,
}

#[derive(Serialize, ToSchema)]
pub(super) struct UpdateCheck {
    current_version: String,
    latest: Option<PublishedRelease>,
}

#[derive(Serialize, ToSchema)]
struct PublishedRelease {
    tag: String,
    version: String,
    url: String,
    update_available: bool,
}

fn select_release(current: Version, releases: Vec<GithubRelease>) -> UpdateCheck {
    let stable = current.pre.is_empty();
    let current_version = current.to_string();
    let current = release::precedence(current);
    let latest = releases
        .into_iter()
        .filter(|item| !(item.draft || stable && item.prerelease))
        .filter_map(|item| {
            let version = release::parse_tag(&item.tag_name)?;
            if stable && !version.pre.is_empty() {
                return None;
            }
            let display = version.to_string();
            Some((release::precedence(version), display, item.tag_name))
        })
        .max_by(|a, b| a.0.cmp(&b.0))
        .map(|(key, version, tag)| PublishedRelease {
            update_available: key > current,
            url: release::release_url(&tag),
            tag,
            version,
        });
    UpdateCheck {
        current_version,
        latest,
    }
}

fn network_error(error: reqwest::Error) -> Error {
    if error.is_timeout() {
        Error(
            StatusCode::GATEWAY_TIMEOUT,
            "连接 GitHub 超时，请重试。".into(),
        )
    } else {
        Error(
            StatusCode::BAD_GATEWAY,
            "无法连接 GitHub，请检查网络后重试。".into(),
        )
    }
}

fn github_error(status: StatusCode) -> Error {
    let message = match status {
        StatusCode::NOT_FOUND => "GitHub 仓库尚未公开或不存在。",
        StatusCode::FORBIDDEN | StatusCode::TOO_MANY_REQUESTS => "GitHub 限制了访问，请稍后重试。",
        _ => "无法读取 GitHub 发布记录，请稍后重试。",
    };
    Error(
        StatusCode::BAD_GATEWAY,
        format!("{message}（HTTP {status}）"),
    )
}

#[utoipa::path(post, path="/api/v1/updates/check", responses(
    (status=200, body=UpdateCheck),
    (status=502, description="GitHub 发布记录不可用"),
    (status=504, description="查询超时")
))]
pub(super) async fn check_update() -> Result<Json<UpdateCheck>> {
    // A dedicated client keeps workbench credentials and source cookies out of this request.
    let client = reqwest::Client::builder()
        .user_agent("OtterTrove")
        .timeout(Duration::from_secs(10))
        .redirect(reqwest::redirect::Policy::none())
        .build()
        .map_err(network_error)?;
    let mut response = client
        .get(format!(
            "https://api.github.com/repos/{}/releases?per_page=100",
            release::REPOSITORY
        ))
        .header(header::ACCEPT, "application/vnd.github+json")
        .send()
        .await
        .map_err(network_error)?;
    if response.status() != StatusCode::OK {
        return Err(github_error(response.status()));
    }
    let mut bytes = Vec::new();
    while let Some(chunk) = response.chunk().await.map_err(network_error)? {
        if bytes.len() + chunk.len() > 8 * 1024 * 1024 {
            return Err(Error(
                StatusCode::BAD_GATEWAY,
                "GitHub 发布记录过大。".into(),
            ));
        }
        bytes.extend_from_slice(&chunk);
    }
    let releases = serde_json::from_slice(&bytes)
        .map_err(|_| Error(StatusCode::BAD_GATEWAY, "GitHub 发布记录格式无效。".into()))?;
    let current = Version::parse(env!("CARGO_PKG_VERSION")).expect("Cargo version is SemVer");
    Ok(Json(select_release(current, releases)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn check(current: &str, tags: &[(&str, bool, bool)]) -> Option<PublishedRelease> {
        let releases = tags
            .iter()
            .map(|&(tag, draft, prerelease)| GithubRelease {
                tag_name: tag.into(),
                draft,
                prerelease,
            })
            .collect();
        select_release(current.parse().unwrap(), releases).latest
    }

    #[test]
    fn compact_betas_are_numeric_and_untrusted_tags_are_ignored() {
        let latest = check(
            "1.2.3-beta2",
            &[
                ("v1.2.3-beta10", false, true),
                ("1.2.3-beta9", false, true),
                ("2.0.0", true, false),
                ("../latest", false, false),
            ],
        )
        .unwrap();
        assert!(latest.update_available);
        assert_eq!(
            latest.url,
            "https://github.com/OtterTrove/OtterTrove/releases/tag/v1.2.3-beta10"
        );
        assert_eq!(latest.version, "1.2.3-beta10");
    }

    #[test]
    fn stable_builds_skip_both_kinds_of_prerelease() {
        let releases = [
            ("v2.0.0-beta1", false, false),
            ("1.4.0", false, true),
            ("1.3.0", false, false),
        ];
        assert_eq!(check("1.2.3", &releases).unwrap().version, "1.3.0");
        assert!(check("1.3.0-rc1", &releases[2..]).unwrap().update_available);
        assert!(!check("1.3.1", &releases).unwrap().update_available);
        assert!(
            !check("1.2.3-beta.2", &[("v1.2.3-beta2+build", false, true)])
                .unwrap()
                .update_available
        );
    }

    #[test]
    fn empty_and_failed_checks_do_not_claim_the_build_is_current() {
        assert!(check("1.0.0", &[]).is_none());
        assert!(check("1.0.0", &[("nightly", false, false)]).is_none());
        assert!(github_error(StatusCode::NOT_FOUND).1.contains("尚未公开"));
        assert!(
            github_error(StatusCode::TOO_MANY_REQUESTS)
                .1
                .contains("限制")
        );
    }
}
