//! Host-side test harness: exercises every ABI function against the live
//! Bilibili.tv API and validates the loopback MPD server. Run with
//! `cargo run --bin zstest --release`.

use serde_json::Value;

fn show(label: &str, v: &Value) {
    let text = serde_json::to_string_pretty(v).unwrap_or_default();
    println!("--- {label} ---");
    let mut lines = text.lines();
    for _ in 0..40 {
        match lines.next() {
            Some(l) => println!("{l}"),
            None => break,
        }
    }
}

fn main() {
    let manifest = ext_bilibili::test_manifest();
    println!("--- zs_manifest ---\n{manifest}");

    // ---- home
    match ext_bilibili::api::home(1) {
        Ok(h) => {
            let sections = h.get("sections").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            println!("--- zs_home: {} sections ---", sections.len());
            for sc in &sections {
                let items = sc.get("items").and_then(|x| x.as_array()).map(|a| a.len()).unwrap_or(0);
                let title = sc.get("title").and_then(|x| x.as_str()).unwrap_or("");
                println!("  [{title}] items={items}");
                if let Some(first) = sc.get("items").and_then(|x| x.as_array()).and_then(|a| a.first()) {
                    println!("    sample: {}", serde_json::to_string(first).unwrap_or_default());
                }
            }
        }
        Err(e) => println!("home ERROR: {e}"),
    }

    // ---- search
    match ext_bilibili::api::search("naruto", 1) {
        Ok(sr) => {
            let items = sr.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default();
            let has_more = sr.get("hasMore").and_then(|x| x.as_bool()).unwrap_or(false);
            println!("--- zs_search('naruto'): {} items hasMore={has_more} ---", items.len());
            if let Some(first) = items.first() {
                println!("    sample: {}", serde_json::to_string(first).unwrap_or_default());
            }
        }
        Err(e) => println!("search ERROR: {e}"),
    }

    // ---- details (season) — use a season id found in home/search
    let season_id = find_season_id();
    if let Some(sid) = &season_id {
        match ext_bilibili::api::details(sid) {
            Ok(d) => {
                let seasons = d.get("seasons").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                println!(
                    "--- zs_details({sid}): '{}' type={} seasons={} ---",
                    d.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                    d.get("type").and_then(|x| x.as_str()).unwrap_or(""),
                    seasons.len()
                );
                for s in &seasons {
                    let eps = s.get("episodes").and_then(|x| x.as_array()).cloned().unwrap_or_default();
                    println!(
                        "  season {}: [{}] episodes={}",
                        s.get("number").and_then(|x| x.as_i64()).unwrap_or(0),
                        s.get("title").and_then(|x| x.as_str()).unwrap_or(""),
                        eps.len()
                    );
                    if let Some(e0) = eps.first() {
                        println!("    ep sample: {}", serde_json::to_string(e0).unwrap_or_default());
                    }
                }
                let _ = show_overview(&d);
            }
            Err(e) => println!("details ERROR: {e}"),
        }
    }

    // ---- details (video) + sources (video)
    match ext_bilibili::api::details("video/2040241964") {
        Ok(d) => {
            println!(
                "--- zs_details(video): '{}' year={:?} ---",
                d.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                d.get("year")
            );
        }
        Err(e) => println!("video details ERROR: {e}"),
    }
    match ext_bilibili::api::sources("video/2040241964") {
        Ok(sr) => test_sources("video/2040241964", &sr),
        Err(e) => println!("video sources ERROR: {e}"),
    }

    // ---- sources (episode)
    if let Some(ep) = find_episode_id() {
        match ext_bilibili::api::sources(&ep) {
            Ok(sr) => test_sources(&ep, &sr),
            Err(e) => println!("ep sources ERROR: {e}"),
        }
    }

    println!("== zstest done ==");
}

fn show_overview(d: &Value) {
    let ov = d.get("overview").and_then(|x| x.as_str()).unwrap_or("");
    let ov: String = ov.chars().take(160).collect();
    println!("    overview: {ov}");
}

fn find_season_id() -> Option<String> {
    let h = ext_bilibili::api::home(1).ok()?;
    let sections = h.get("sections").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    for sc in &sections {
        for it in sc.get("items").and_then(|x| x.as_array()).cloned().unwrap_or_default() {
            if let Some(id) = it.get("id").and_then(|x| x.as_str()) {
                if id.starts_with("season/") {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

fn find_episode_id() -> Option<String> {
    let sid = find_season_id()?;
    let d = ext_bilibili::api::details(&sid).ok()?;
    let seasons = d.get("seasons").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    for s in seasons {
        if let Some(e0) = s.get("episodes").and_then(|x| x.as_array()).and_then(|a| a.first()) {
            return e0.get("id").and_then(|x| x.as_str()).map(|x| x.to_string());
        }
    }
    None
}

fn test_sources(label: &str, sr: &Value) {
    let sources = sr.get("sources").and_then(|x| x.as_array()).cloned().unwrap_or_default();
    println!("--- zs_sources({label}): {} sources ---", sources.len());
    for s in &sources {
        let url = s.get("url").and_then(|x| x.as_str()).unwrap_or("");
        let short: String = url.chars().take(90).collect();
        println!(
            "  [{}] {} type={} quality={} url={}...",
            s.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("id").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("type").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("quality").and_then(|x| x.as_str()).unwrap_or(""),
            short
        );
    }
    // Validate loopback MPD if present
    for s in &sources {
        let url = s.get("url").and_then(|x| x.as_str()).unwrap_or("");
        if s.get("type").and_then(|x| x.as_str()) == Some("dash") && url.starts_with("http://127.0.0.1") {
            println!("--- fetching loopback MPD {url} ---");
            match ureq::get(url).timeout(std::time::Duration::from_secs(10)).call() {
                Ok(resp) => {
                    let body = resp.into_string().unwrap_or_default();
                    let head: String = body.chars().take(400).collect();
                    println!("MPD status ok, {} bytes:\n{head}\n...", body.len());
                }
                Err(e) => println!("MPD fetch ERROR: {e}"),
            }
            break;
        }
    }
}
