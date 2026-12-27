//! Проверка обновлений через релизы GitHub, общая для десктопа и Android.

use std::sync::atomic::{AtomicU64, Ordering};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

/// Как часто спрашивать GitHub. У оригинала UPDATE_POLL_INTERVAL_MS — те же 30 минут.
pub const POLL: Duration = Duration::from_secs(30 * 60);

/// До какого времени (секунды Unix) GitHub просил больше не спрашивать (#128).
static RETRY_AT: AtomicU64 = AtomicU64::new(0);

pub const MAX_EXE: u64 = 192 * 1024 * 1024;
pub const ASSET: &str = "Sona-Native.exe";

/// Принимаем только репозитории на github.com без учётных данных, query и произвольных путей.
pub fn repository(value: &str) -> Option<String> {
    let v = value.trim().trim_end_matches('/');
    let slug = v.strip_prefix("https://github.com/").unwrap_or(v);
    let slug = slug.strip_suffix(".git").unwrap_or(slug);
    let (owner, repo) = slug.split_once('/')?;
    if owner.is_empty() || owner.len() > 39 || owner.starts_with('-') || owner.ends_with('-')
        || !owner.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
        || matches!(repo, "" | "." | "..") || repo.len() > 100
        || !repo.bytes().all(|b| b.is_ascii_alphanumeric() || b"-_.".contains(&b))
    { return None; }
    Some(format!("https://github.com/{slug}"))
}

fn trusted_url(url: &reqwest::Url) -> bool {
    url.scheme() == "https" && url.username().is_empty() && url.password().is_none()
        && url.port().is_none() && matches!(url.host_str(), Some("github.com" | "api.github.com"
            | "release-assets.githubusercontent.com" | "objects.githubusercontent.com"
            | "github-releases.githubusercontent.com"))
}

/// Сведения о приложении для запросов к GitHub Releases.
#[derive(Clone, Copy)]
pub struct AppInfo<'a> {
    pub name: &'a str,
    pub version: &'a str,
    pub repository: &'a str,
}

#[derive(Clone, Debug)]
pub struct Release {
    pub version: String,
    /// Страница релиза на GitHub (или ссылка на APK для Android).
    pub page: String,
    /// Exe: адрес, размер и SHA-256. Нет — обновить можно только руками.
    pub exe: Option<(String, u64, String)>,
}

/// Страница GitHub Release с изменениями в новой версии.
pub fn changes_url(app: AppInfo<'_>, version: &str) -> String {
    format!("{}/releases/tag/v{version}", app.repository)
}

/// HTTP-клиент с обязательным для GitHub API заголовком User-Agent.
pub fn http_client(app: AppInfo<'_>) -> Result<reqwest::blocking::Client, String> {
    reqwest::blocking::Client::builder()
        .https_only(true)
        .redirect(reqwest::redirect::Policy::custom(|attempt| {
            if attempt.previous().len() >= 5 || !trusted_url(attempt.url()) {
                attempt.error("неожиданный адрес GitHub")
            } else { attempt.follow() }
        }))
        .user_agent(format!("{}/{}", app.name, app.version))
        .timeout(Duration::from_secs(30))
        .connect_timeout(Duration::from_secs(10))
        .build()
        .map_err(|e| e.to_string())
}

/// «v1.2.3» / «1.2.3» → (1, 2, 3). Пре-релизы (`/releases/latest` их и так не отдаёт) не нужны.
fn parse_version(s: &str) -> Option<(u32, u32, u32)> {
    let mut it = s.strip_prefix('v').unwrap_or(s).split('.');
    let part = |value: &str| {
        let n = value.parse::<u16>().ok()?;
        (value == n.to_string()).then_some(u32::from(n))
    };
    let version = (part(it.next()?)?, part(it.next()?)?, part(it.next()?)?);
    it.next().is_none().then_some(version)
}

fn unix_now() -> u64 {
    SystemTime::now().duration_since(UNIX_EPOCH).map(|d| d.as_secs()).unwrap_or(0)
}

/// Отказ из-за лимита запросов: когда спросить снова. Как велит документация GitHub
/// («Exceeding the rate limit»): через `Retry-After` секунд, а при `X-RateLimit-Remaining: 0` —
/// в `X-RateLimit-Reset`, и не раньше чем через минуту. None — отказ по другой причине.
fn retry_at(headers: &reqwest::header::HeaderMap, now: u64) -> Option<u64> {
    let num = |name: &str| headers.get(name)?.to_str().ok()?.trim().parse::<u64>().ok();
    let at = match num("retry-after") {
        Some(secs) => now.saturating_add(secs),
        None if num("x-ratelimit-remaining") == Some(0) => num("x-ratelimit-reset")?,
        None => return None,
    };
    Some(at.max(now + 60))
}

/// «GitHub ограничил запросы до 15:12» — по местному времени.
fn limited(at: u64) -> String {
    let time = chrono::DateTime::from_timestamp(at as i64, 0)
        .map(|t| t.with_timezone(&chrono::Local).format("%H:%M").to_string())
        .unwrap_or_default();
    format!("GitHub ограничил запросы до {time}")
}

/// Когда проверять снова: через полчаса, а после отказа по лимиту — не раньше, чем разрешил GitHub.
pub fn next_check() -> Duration {
    POLL.max(Duration::from_secs(RETRY_AT.load(Ordering::Relaxed).saturating_sub(unix_now())))
}

/// Последний релиз, если он новее запущенной версии.
pub fn check(app: AppInfo<'_>) -> Result<Option<Release>, String> {
    // Пока лимит не сброшен, GitHub всё равно ответит 403: запрос не тратим.
    let at = RETRY_AT.load(Ordering::Relaxed);
    if at > unix_now() {
        return Err(limited(at));
    }
    let repo = repository(app.repository).ok_or("Укажи публичный репозиторий GitHub")?;
    let api = repo.replacen("https://github.com/", "https://api.github.com/repos/", 1);
    let resp = http_client(app)?.get(format!("{api}/releases/latest")).send().map_err(|e| crate::config::chain(&e))?;
    if resp.status() == reqwest::StatusCode::NOT_FOUND {
        return Err("Нет публичного релиза. Проверь адрес и доступность репозитория.".into());
    }
    if !resp.status().is_success() {
        if let Some(at) = retry_at(resp.headers(), unix_now()) {
            RETRY_AT.store(at, Ordering::Relaxed);
            return Err(format!("{} (HTTP {})", limited(at), resp.status().as_u16()));
        }
        return Err(format!("GitHub: HTTP {}", resp.status()));
    }
    use std::io::Read;
    let v = serde_json::from_reader(resp.take(2 * 1024 * 1024))
        .map_err(|_| "Не удалось прочитать ответ GitHub")?;
    parse_release(app, &v)
}

fn parse_release(app: AppInfo<'_>, v: &serde_json::Value) -> Result<Option<Release>, String> {
    if v["draft"] == true || v["prerelease"] == true { return Ok(None); }
    let repo = repository(app.repository).ok_or("Некорректный адрес репозитория")?;
    let tag = v["tag_name"].as_str().ok_or("У релиза нет версии")?;
    let (Some(latest), Some(current)) = (parse_version(tag), parse_version(app.version)) else {
        return Err("Ожидается стабильная версия вида v1.2.3".into());
    };
    if latest <= current { return Ok(None); }
    let assets = v["assets"].as_array().map(Vec::as_slice).unwrap_or_default();
    let expected = format!("{repo}/releases/download/{tag}/{ASSET}");
    let exe = assets.iter().find(|a| a["name"] == ASSET).and_then(|a| {
        let size = a["size"].as_u64()?;
        let sha = a["digest"].as_str()?.strip_prefix("sha256:")?;
        let url = a["browser_download_url"].as_str()?;
        if a["state"] != "uploaded" || !(1..=MAX_EXE).contains(&size)
            || sha.len() != 64 || !sha.bytes().all(|c| c.is_ascii_hexdigit())
            || !url.eq_ignore_ascii_case(&expected) || !url.ends_with(ASSET)
        { return None; }
        Some((url.to_string(), size, sha.to_ascii_lowercase()))
    });
    let mut page = format!("{repo}/releases/tag/{tag}");
    if cfg!(target_os = "android") {
        let apk = format!("{}-arm64-v8a.apk", app.name);
        if assets.iter().any(|a| a["name"] == apk) {
            page = format!("{repo}/releases/download/{tag}/{apk}");
        }
    }
    Ok(Some(Release { version: tag.trim_start_matches('v').to_owned(), page, exe }))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn versions() {
        assert_eq!(parse_version("v0.2.0"), Some((0, 2, 0)));
        assert_eq!(parse_version("1.10.0"), Some((1, 10, 0)));
        for bad in ["v2.0.0-beta", "v2.0", "v2.0.1.1", "v2.03.1", "v2.0.1/other", "vv2.3.4"] {
            assert!(parse_version(bad).is_none());
        }
        assert!(parse_version("v0.10.0") > parse_version("0.9.9"));
        assert_eq!(parse_version("latest"), None);
    }

    #[test]
    fn only_a_github_project_and_trusted_redirects() {
        let expected = Some("https://github.com/example/Sona".to_string());
        for v in ["example/Sona", "https://github.com/example/Sona/", "example/Sona.git"] {
            assert_eq!(repository(v), expected);
        }
        for v in ["", "http://github.com/a/b", "https://github.com.evil/a/b", "foo/..",
                  "owner/repo/issues", "owner/repo?a", "a@b/c", "example/%2e"] {
            assert_eq!(repository(v), None);
        }
        for v in ["http://github.com/a", "https://github.com:3456/a", "https://example.net/a"] {
            assert!(!trusted_url(&reqwest::Url::parse(v).unwrap()));
        }
        assert!(trusted_url(&reqwest::Url::parse("https://release-assets.githubusercontent.com/file").unwrap()));
    }

    #[test]
    fn stable_update_requires_matching_asset_size_and_digest() {
        let app = AppInfo {name:"Sona",version:"1.2.2",repository:"https://github.com/Example/Sona"};
        let v = serde_json::json!({"tag_name":"v1.2.3", "html_url":"https://other.invalid",
            "assets":[{"name":ASSET,"digest": format!("sha256:{}", "ab".repeat(32)), "size":121, "state":"uploaded",
            "browser_download_url":"https://github.com/Example/Sona/releases/download/v1.2.3/Sona-Native.exe"}]});
        let release = parse_release(app,&v).unwrap().unwrap();
        assert_eq!(release.version,"1.2.3");
        assert_eq!(release.exe.unwrap().1,121);
        assert_eq!(release.page,"https://github.com/Example/Sona/releases/tag/v1.2.3");
        for (k, bad) in [("size",serde_json::json!(MAX_EXE+1)), ("size",serde_json::json!(0)),
            ("state","open".into()), ("digest","sha256:12".into()), ("name","other.exe".into()),
            ("browser_download_url","https://github.com/Other/Sona/releases/download/v1.2.3/Sona-Native.exe".into())] {
            let mut item = v.clone();
            item["assets"][0][k] = bad;
            assert!(parse_release(app,&item).unwrap().unwrap().exe.is_none());
        }
        for (k,val) in [("draft",true.into()),("prerelease",true.into()),("tag_name","v1.2.2".into()),("tag_name","v0.9.9".into())] {
            let mut item = v.clone(); item[k] = val;
            assert!(parse_release(app, &item).unwrap().is_none());
        }
    }

    #[test]
    fn rate_limit() {
        let headers = |pairs: &[(&'static str, &str)]| {
            let mut h = reqwest::header::HeaderMap::new();
            for (name, value) in pairs {
                h.insert(*name, value.parse().unwrap());
            }
            h
        };
        assert_eq!(retry_at(&headers(&[("retry-after", "120")]), 1000), Some(1120));
        assert_eq!(retry_at(&headers(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "4600")]), 1000), Some(4600));
        // Сброс по часам GitHub уже прошёл — всё равно ждём минуту.
        assert_eq!(retry_at(&headers(&[("x-ratelimit-remaining", "0"), ("x-ratelimit-reset", "900")]), 1000), Some(1060));
        // 403 не из-за лимита.
        assert_eq!(retry_at(&headers(&[("x-ratelimit-remaining", "41"), ("x-ratelimit-reset", "4600")]), 1000), None);
        assert_eq!(retry_at(&headers(&[]), 1000), None);
    }
}
