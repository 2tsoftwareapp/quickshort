//! `quickshort mcp` — a stdio MCP server (#86) so AI agents and scripts
//! can drive the app's own pipeline instead of shelling out per call.
//! One JSON-RPC message per line on stdin; same shape back on stdout.
//!
//! Hand-rolled instead of `rmcp`: the server needs exactly four tools
//! and three methods, and a line-delimited JSON-RPC loop is ~200 lines
//! that keep the binary dependency-free. Tools mirror the CLI commands
//! — `capture`, `ocr`, `diff`, `redact` — returning the same JSON the
//! `--json` flag prints.

use anyhow::{Context, Result};
use std::io::{BufRead, Write};
use std::path::PathBuf;

const PROTOCOL: &str = "2024-11-05";

pub fn run() -> Result<()> {
    let stdin = std::io::stdin();
    let stdout = std::io::stdout();
    for line in stdin.lock().lines() {
        let line = line?;
        if line.trim().is_empty() {
            continue;
        }
        let req: serde_json::Value = match serde_json::from_str(&line) {
            Ok(v) => v,
            Err(_) => continue, // an MCP peer sends JSON; junk is ignored
        };
        // Notifications carry no id — they get no response.
        let Some(id) = req.get("id").cloned() else {
            continue;
        };
        let method = req.get("method").and_then(|m| m.as_str()).unwrap_or("");
        let resp = match method {
            "initialize" => ok(
                id,
                serde_json::json!({
                    "protocolVersion": PROTOCOL,
                    "capabilities": {"tools": {}},
                    "serverInfo": {"name": "quickshort", "version": env!("CARGO_PKG_VERSION")},
                }),
            ),
            "ping" => ok(id, serde_json::json!({})),
            "tools/list" => ok(id, serde_json::json!({"tools": tools()})),
            "tools/call" => {
                let p = &req["params"];
                let name = p["name"].as_str().unwrap_or("");
                call(id, name, &p["arguments"])
            }
            other => err(id, -32601, &format!("unknown method {other}")),
        };
        let mut out = stdout.lock();
        writeln!(out, "{resp}")?;
        out.flush()?;
    }
    Ok(())
}

fn ok(id: serde_json::Value, result: serde_json::Value) -> serde_json::Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "result": result})
}

fn err(id: serde_json::Value, code: i64, msg: &str) -> serde_json::Value {
    serde_json::json!({"jsonrpc": "2.0", "id": id, "error": {"code": code, "message": msg}})
}

/// Tool result is content blocks; ours are the same JSON the CLI emits
/// plus a "path" to any file the tool wrote.
fn call(id: serde_json::Value, name: &str, args: &serde_json::Value) -> serde_json::Value {
    let r = match name {
        "quickshort_capture" => tool_capture(args),
        "quickshort_ocr" => tool_ocr(args),
        "quickshort_diff" => tool_diff(args),
        "quickshort_redact" => tool_redact(args),
        "quickshort_qr" => tool_qr(args),
        "quickshort_search" => tool_search(args),
        "quickshort_devices" => tool_devices(args),
        other => return err(id, -32602, &format!("no such tool {other}")),
    };
    match r {
        Ok(v) => ok(
            id,
            serde_json::json!({"content": [{"type": "text", "text": v.to_string()}]}),
        ),
        Err(e) => ok(
            id,
            serde_json::json!({
                "content": [{"type": "text", "text": format!("{e:#}")}],
                "isError": true,
            }),
        ),
    }
}

fn tools() -> serde_json::Value {
    serde_json::json!([
        {
            "name": "quickshort_capture",
            "description": "Capture a screen region to a PNG file. Args: x,y,w,h in logical pixels.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "x": {"type": "integer"}, "y": {"type": "integer"},
                    "w": {"type": "integer"}, "h": {"type": "integer"},
                },
                "required": ["x", "y", "w", "h"],
            },
        },
        {
            "name": "quickshort_ocr",
            "description": "OCR an image file: full text plus per-word boxes.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "path": {"type": "string"},
                    "lang": {"type": "string"},
                },
                "required": ["path"],
            },
        },
        {
            "name": "quickshort_diff",
            "description": "Visual-diff two same-sized images: change ratio, boxes, annotated PNG.",
            "inputSchema": {
                "type": "object",
                "properties": {
                    "a": {"type": "string"}, "b": {"type": "string"},
                },
                "required": ["a", "b"],
            },
        },
        {
            "name": "quickshort_redact",
            "description": "Auto-redact secrets (Safe Share detector) into a new PNG.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"],
            },
        },
        {
            "name": "quickshort_qr",
            "description": "Decode every QR code in an image file.",
            "inputSchema": {
                "type": "object",
                "properties": {"path": {"type": "string"}},
                "required": ["path"],
            },
        },
        {
            "name": "quickshort_search",
            "description": "Search the screenshot memory index (FTS over OCR'd captures): matching capture file paths.",
            "inputSchema": {
                "type": "object",
                "properties": {"query": {"type": "string"}},
                "required": ["query"],
            },
        },
        {
            "name": "quickshort_devices",
            "description": "List microphone sources usable as record_mic_device.",
            "inputSchema": {"type": "object", "properties": {}},
        },
    ])
}

fn num(v: &serde_json::Value, k: &str) -> Result<i32> {
    v.get(k)
        .and_then(|v| v.as_i64())
        .map(|n| n as i32)
        .with_context(|| format!("tool arg {k} must be an integer"))
}

fn str_arg<'v>(v: &'v serde_json::Value, k: &str) -> Result<&'v str> {
    v.get(k)
        .and_then(|v| v.as_str())
        .with_context(|| format!("tool arg {k} must be a string"))
}

fn tmp_png(tag: &str) -> PathBuf {
    std::env::temp_dir().join(format!(
        "quickshort-{tag}-{}.png",
        std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_millis())
            .unwrap_or(0)
    ))
}

fn open(path: &str) -> Result<image::RgbaImage> {
    image::open(path)
        .with_context(|| format!("open {path}"))
        .map(|d| d.to_rgba8())
}

fn tool_capture(a: &serde_json::Value) -> Result<serde_json::Value> {
    let (x, y, w, h) = (num(a, "x")?, num(a, "y")?, num(a, "w")?, num(a, "h")?);
    anyhow::ensure!(w > 0 && h > 0, "w/h must be positive");
    let img = crate::cli::capture_region(qs_core::Rect::new(x, y, w as u32, h as u32))?;
    let out = tmp_png("capture");
    img.save(&out).with_context(|| format!("save {}", out.display()))?;
    Ok(serde_json::json!({"path": out, "width": img.width(), "height": img.height()}))
}

fn tool_ocr(a: &serde_json::Value) -> Result<serde_json::Value> {
    let img = open(str_arg(a, "path")?)?;
    let lang = str_arg(a, "lang")
        .unwrap_or("auto")
        .to_string();
    let lines = qs_ocr::extract_lines(&img, &lang).context("ocr failed")?;
    let text = lines.iter().map(|l| l.text.as_str()).collect::<Vec<_>>().join("\n");
    let boxes: Vec<serde_json::Value> = lines
        .iter()
        .flat_map(|l| {
            l.words.iter().map(|w| {
                serde_json::json!({"x": w.x, "y": w.y, "w": w.w, "h": w.h, "text": w.text})
            })
        })
        .collect();
    Ok(serde_json::json!({"text": text, "boxes": boxes, "lang": lang}))
}

fn tool_diff(a: &serde_json::Value) -> Result<serde_json::Value> {
    let ia = open(str_arg(a, "a")?)?;
    let ib = open(str_arg(a, "b")?)?;
    let report = qs_edit::diff::diff(&ia, &ib)?;
    let out = tmp_png("diff");
    report.image.save(&out)?;
    Ok(serde_json::json!({
        "changed_ratio": report.changed_ratio,
        "changed_px": report.changed_px,
        "diff_image": out,
        "boxes": report.boxes.iter().map(|b| serde_json::json!({
            "x": b.rect.x, "y": b.rect.y, "w": b.rect.w, "h": b.rect.h, "px": b.pixels,
        })).collect::<Vec<_>>(),
    }))
}

fn tool_redact(a: &serde_json::Value) -> Result<serde_json::Value> {
    let path = str_arg(a, "path")?;
    let mut img = open(path)?;
    let lang = crate::config::Config::load().ocr_lang;
    let hits = crate::safe_share::try_scan(&img, &lang)?;
    crate::safe_share::cover(&mut img, &hits);
    let out = tmp_png("redacted");
    qs_library::thumbs::forget(&out);
    img.save(&out).with_context(|| format!("save {}", out.display()))?;
    Ok(serde_json::json!({
        "path": out,
        "redacted": hits.len(),
        "kinds": crate::safe_share::describe(&hits),
    }))
}

fn tool_qr(a: &serde_json::Value) -> Result<serde_json::Value> {
    let img = open(str_arg(a, "path")?)?;
    let codes = qs_ocr::qr::decode(&img);
    Ok(serde_json::json!({"codes": codes}))
}

fn tool_search(a: &serde_json::Value) -> Result<serde_json::Value> {
    let query = str_arg(a, "query")?;
    let mem = qs_library::memory::Memory::open_default().context("open search index")?;
    let hits = mem.search(query).context("search failed")?;
    Ok(serde_json::json!({"query": query, "results": hits}))
}

fn tool_devices(_a: &serde_json::Value) -> Result<serde_json::Value> {
    let devs = crate::audiodev::list_mics().context("list audio devices")?;
    Ok(serde_json::json!({"devices": devs}))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tools_call_returns_content_or_error_never_panics() {
        let id = serde_json::json!(1);
        let r = call(id.clone(), "quickshort_ocr", &serde_json::json!({"path": "/nope.png"}));
        assert!(r["result"]["isError"].as_bool().unwrap_or(false));
        let r = call(id.clone(), "nope", &serde_json::json!({}));
        assert_eq!(r["error"]["code"], -32602);
    }

    #[test]
    fn tool_list_is_stable() {
        let t = tools();
        assert_eq!(t.as_array().unwrap().len(), 7);
        assert_eq!(t[0]["name"], "quickshort_capture");
    }
}
