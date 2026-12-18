//! `quickshort report <evidence-dir>` — Bug Report Pack (#83): build a
//! structured report from an evidence session folder and emit
//! `REPORT.md`, optionally as a GitHub issue with the screenshots
//! inlined via the repository's contents API.
//!
//! Markdown export is free for everyone; pushing to a tracker needs a
//! token in `QS_GITHUB_TOKEN` (never written to disk).

use anyhow::{Context, Result};
use base64::Engine;
use std::path::PathBuf;

const API: &str = "https://api.github.com";

pub struct Cli {
    dir: PathBuf,
    title: String,
    severity: String,
    expected: String,
    actual: String,
    github: Option<String>,
}

/// `quickshort report DIR [--title T] [--severity S] [--expected E]
/// [--actual A] [--github owner/repo]`
pub fn parse_cli(args: &[String]) -> Result<Cli> {
    let mut it = args.iter();
    let dir = it.next().context("report needs the evidence DIR")?;
    let mut cli = Cli {
        dir: PathBuf::from(dir),
        title: String::new(),
        severity: String::new(),
        expected: String::new(),
        actual: String::new(),
        github: None,
    };
    while let Some(a) = it.next() {
        let mut v = |flag: &str| {
            it.next()
                .map(String::as_str)
                .with_context(|| format!("{flag} needs a value"))
        };
        match a.as_str() {
            "--title" => cli.title = v("--title")?.to_string(),
            "--severity" => cli.severity = v("--severity")?.to_string(),
            "--expected" => cli.expected = v("--expected")?.to_string(),
            "--actual" => cli.actual = v("--actual")?.to_string(),
            "--github" => cli.github = Some(v("--github")?.to_string()),
            other => anyhow::bail!("unknown report flag {other:?}"),
        }
    }
    Ok(cli)
}

pub fn run(args: &[String]) -> Result<()> {
    let cli = parse_cli(args)?;
    let cases = qs_report::scan_dir(&cli.dir)?;
    anyhow::ensure!(!cases.is_empty(), "no TC-NNN_MM.png captures in {}", cli.dir.display());
    let shots: usize = cases.iter().map(|c| c.steps.len()).sum();

    let mut pack = qs_report::ReportPack {
        title: if cli.title.is_empty() {
            format!("Bug report {}", cases[0].id)
        } else {
            cli.title.clone()
        },
        severity: cli.severity.clone(),
        environment: environment(&cases),
        expected: cli.expected.clone(),
        actual: cli.actual.clone(),
        cases,
    };

    match &cli.github {
        Some(repo) => {
            let url = create_issue(repo, &mut pack)?;
            println!("{url}");
        }
        None => {
            // Local pack: images referenced relative to REPORT.md.
            let md = qs_report::to_markdown(&pack, |p| {
                p.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
            let out = cli.dir.join("REPORT.md");
            qs_core::fs::write_private(&out, md.as_bytes())
                .with_context(|| format!("write {}", out.display()))?;
            println!("wrote {} ({shots} screenshots)", out.display());
        }
    }
    Ok(())
}

/// Environment facts the issue calls "môi trường": OS, app in focus,
/// resolution from the first capture, quickshort version.
fn environment(cases: &[qs_report::Case]) -> Vec<(String, String)> {
    let mut env = vec![
        ("OS".into(), std::env::consts::OS.to_string()),
        ("Quickshort".into(), env!("CARGO_PKG_VERSION").to_string()),
    ];
    if let Some(app) = crate::frontmost::frontmost_app_name() {
        env.push(("App in focus".into(), app));
    }
    if let Some(img) = cases.iter().flat_map(|c| c.steps.iter()).next() {
        if let Ok(d) = image::image_dimensions(&img.image) {
            env.push(("Capture".into(), format!("{}x{}", d.0, d.1)));
        }
    }
    env
}

/// Push the pack to `owner/repo`: images go to `.bug-reports/<ts>/` on
/// the default branch (issue bodies can't attach files over the API),
/// then the issue body inlines their raw URLs.
fn create_issue(repo: &str, pack: &mut qs_report::ReportPack) -> Result<String> {
    let token = std::env::var("QS_GITHUB_TOKEN")
        .context("QS_GITHUB_TOKEN is not set — a token with repo scope is required")?;
    let ts = std::time::SystemTime::now()
        .duration_since(std::time::UNIX_EPOCH)?
        .as_secs();
    let agent = crate::http::agent();
    let gh = |req: ureq::RequestBuilder<ureq::typestate::WithBody>| req
        .header("authorization", format!("Bearer {token}"))
        .header("accept", "application/vnd.github+json")
        .header("x-github-api-version", "2022-11-28");

    // upload every step image; remember its raw URL
    let mut urls: std::collections::HashMap<PathBuf, String> = Default::default();
    for case in &pack.cases {
        for (i, step) in case.steps.iter().enumerate() {
            let name = step
                .image
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_else(|| format!("step{i}.png"));
            let bytes = std::fs::read(&step.image)
                .with_context(|| format!("read {}", step.image.display()))?;
            let b64 = base64::engine::general_purpose::STANDARD.encode(&bytes);
            let mut put = gh(agent.put(format!(
                "{API}/repos/{repo}/contents/.bug-reports/{ts}/{name}"
            )))
            .send_json(serde_json::json!({
                "message": format!("bug report assets: {}", pack.title),
                "content": b64,
            }))
            .with_context(|| format!("upload {name} to {repo}"))?;
            let v: serde_json::Value = put.body_mut().read_json()?;
            let url = v["content"]["download_url"]
                .as_str()
                .map(str::to_owned)
                .with_context(|| format!("no download_url for {name}"))?;
            urls.insert(step.image.clone(), url);
        }
    }

    let body = qs_report::to_markdown(pack, |p| {
        urls.get(p).cloned().unwrap_or_else(|| p.display().to_string())
    });
    let mut resp = gh(agent.post(format!("{API}/repos/{repo}/issues")))
        .send_json(serde_json::json!({ "title": pack.title, "body": body }))
        .context("create issue")?;
    let v: serde_json::Value = resp.body_mut().read_json()?;
    v["html_url"]
        .as_str()
        .map(str::to_owned)
        .context("issue response has no html_url")
}
