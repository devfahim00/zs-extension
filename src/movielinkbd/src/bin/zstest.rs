//! Host-side test harness: exercises every ABI function against the live
//! MovieLinkBD site. Run with `cargo run --bin zstest --release`.

use serde_json::Value;

fn main() {
    let manifest = ext_movielinkbd::test_manifest();
    println!("--- zs_manifest ---\n{manifest}");

    // ---- home
    match ext_movielinkbd::api::home(1) {
        Ok(h) => {
            let sections = h
                .get("sections")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            println!("--- zs_home: {} sections ---", sections.len());
            for sc in &sections {
                let items = sc
                    .get("items")
                    .and_then(|x| x.as_array())
                    .map(|a| a.len())
                    .unwrap_or(0);
                let title = sc.get("title").and_then(|x| x.as_str()).unwrap_or("");
                println!("  [{title}] items={items}");
                if let Some(first) = sc
                    .get("items")
                    .and_then(|x| x.as_array())
                    .and_then(|a| a.first())
                {
                    println!("    sample: {}", serde_json::to_string(first).unwrap_or_default());
                }
            }
        }
        Err(e) => println!("home ERROR: {e}"),
    }

    // ---- search
    match ext_movielinkbd::api::search("salaar", 1) {
        Ok(sr) => {
            let items = sr
                .get("items")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            let has_more = sr.get("hasMore").and_then(|x| x.as_bool()).unwrap_or(false);
            println!(
                "--- zs_search('salaar'): {} items hasMore={has_more} ---",
                items.len()
            );
            if let Some(first) = items.first() {
                println!("    sample: {}", serde_json::to_string(first).unwrap_or_default());
            }

            // ---- details + sources for the first movie hit
            if let Some(mid) = items
                .first()
                .and_then(|i| i.get("id"))
                .and_then(|x| x.as_str())
            {
                test_details_and_sources(mid);
            }
        }
        Err(e) => println!("search ERROR: {e}"),
    }

    // ---- series details + episode sources
    if let Some(series_id) = find_series_id() {
        test_details_and_sources(&series_id);
    }

    println!("== zstest done ==");
}

fn find_series_id() -> Option<String> {
    let h = ext_movielinkbd::api::home(1).ok()?;
    let sections = h
        .get("sections")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    for sc in sections {
        for it in sc
            .get("items")
            .and_then(|x| x.as_array())
            .cloned()
            .unwrap_or_default()
        {
            if it.get("type").and_then(|x| x.as_str()) == Some("tv") {
                if let Some(id) = it.get("id").and_then(|x| x.as_str()) {
                    return Some(id.to_string());
                }
            }
        }
    }
    None
}

fn test_details_and_sources(mid: &str) {
    match ext_movielinkbd::api::details(mid) {
        Ok(d) => {
            let seasons = d
                .get("seasons")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            println!(
                "--- zs_details({mid}): '{}' type={} year={:?} seasons={} ---",
                d.get("name").and_then(|x| x.as_str()).unwrap_or(""),
                d.get("type").and_then(|x| x.as_str()).unwrap_or(""),
                d.get("year"),
                seasons.len()
            );
            let ov = d
                .get("overview")
                .and_then(|x| x.as_str())
                .unwrap_or("");
            let ov: String = ov.chars().take(140).collect();
            println!("    overview: {ov}");
            println!(
                "    genres: {:?}",
                d.get("genres").and_then(|x| x.as_array()).cloned().unwrap_or_default()
            );
            for s in &seasons {
                let eps = s
                    .get("episodes")
                    .and_then(|x| x.as_array())
                    .cloned()
                    .unwrap_or_default();
                println!(
                    "  season {}: {} episodes",
                    s.get("number").and_then(|x| x.as_i64()).unwrap_or(0),
                    eps.len()
                );
                if let Some(e0) = eps.first() {
                    println!("    ep sample: {}", serde_json::to_string(e0).unwrap_or_default());
                }
            }

            // sources: for movies use the media id, for TV use first episode id
            let target = seasons
                .first()
                .and_then(|s| {
                    s.get("episodes")
                        .and_then(|x| x.as_array())
                        .and_then(|a| a.first())
                })
                .and_then(|e| e.get("id"))
                .and_then(|x| x.as_str())
                .map(|x| x.to_string())
                .unwrap_or_else(|| mid.to_string());
            match ext_movielinkbd::api::sources(&target) {
                Ok(sr) => test_sources(&target, &sr),
                Err(e) => println!("sources({target}) ERROR: {e}"),
            }
        }
        Err(e) => println!("details({mid}) ERROR: {e}"),
    }
}

fn test_sources(label: &str, sr: &Value) {
    let sources = sr
        .get("sources")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    println!("--- zs_sources({label}): {} sources ---", sources.len());
    for s in &sources {
        let url = s.get("url").and_then(|x| x.as_str()).unwrap_or("");
        let short: String = url.chars().take(80).collect();
        println!(
            "  [{}] type={} quality={} subs={} url={}...",
            s.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("type").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("quality").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("subtitles")
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0),
            short
        );
    }

    // Verify the first HLS playlist is actually reachable.
    for s in &sources {
        if s.get("type").and_then(|x| x.as_str()) == Some("hls") {
            let url = s.get("url").and_then(|x| x.as_str()).unwrap_or("");
            println!("--- probing HLS {url} ---");
            match ureq::get(url)
                .set(
                    "User-Agent",
                    "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/128.0.0.0 Safari/537.36",
                )
                .timeout(std::time::Duration::from_secs(15))
                .call()
            {
                Ok(resp) => {
                    let body = resp.into_string().unwrap_or_default();
                    println!("HLS status ok, {} bytes, first line: {}", body.len(), body.lines().next().unwrap_or(""));
                }
                Err(e) => println!("HLS probe ERROR: {e}"),
            }
            break;
        }
    }
}
