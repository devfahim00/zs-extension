//! Host-side test harness: exercises every ABI function against the live
//! VideoXXX site. Run with `cargo run --bin zstest --release`.

fn main() {
    let manifest = ext_videoxxx::test_manifest();
    println!("--- zs_manifest ---\n{manifest}");

    // ---- home
    match ext_videoxxx::api::home(1) {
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

    // ---- home page 2 (pagination)
    match ext_videoxxx::api::home(2) {
        Ok(h) => {
            let sections = h
                .get("sections")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            let count = sections
                .first()
                .and_then(|s| s.get("items"))
                .and_then(|x| x.as_array())
                .map(|a| a.len())
                .unwrap_or(0);
            println!(
                "--- zs_home(2): {} sections, first has {count} items, hasMore={:?} ---",
                sections.len(),
                h.get("hasMore").and_then(|x| x.as_bool())
            );
        }
        Err(e) => println!("home(2) ERROR: {e}"),
    }

    // ---- search
    match ext_videoxxx::api::search("desi", 1) {
        Ok(sr) => {
            let items = sr
                .get("items")
                .and_then(|x| x.as_array())
                .cloned()
                .unwrap_or_default();
            let has_more = sr.get("hasMore").and_then(|x| x.as_bool()).unwrap_or(false);
            println!("--- zs_search('desi'): {} items hasMore={has_more} ---", items.len());
            if let Some(first) = items.first() {
                println!("    sample: {}", serde_json::to_string(first).unwrap_or_default());
            }

            // ---- details + sources for the first hit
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

    println!("== zstest done ==");
}

fn test_details_and_sources(mid: &str) {
    match ext_videoxxx::api::details(mid) {
        Ok(d) => {
            println!(
                "--- zs_details: '{}' ---",
                d.get("name").and_then(|x| x.as_str()).unwrap_or("")
            );
            let ov = d.get("overview").and_then(|x| x.as_str()).unwrap_or("");
            let ov: String = ov.chars().take(160).collect();
            println!("    overview: {ov}");
            println!(
                "    poster: {}",
                d.get("poster").and_then(|x| x.as_str()).unwrap_or("null")
            );

            match ext_videoxxx::api::sources(mid) {
                Ok(sr) => test_sources(mid, &sr),
                Err(e) => println!("sources({mid}) ERROR: {e}"),
            }
        }
        Err(e) => println!("details({mid}) ERROR: {e}"),
    }
}

fn test_sources(label: &str, sr: &serde_json::Value) {
    let sources = sr
        .get("sources")
        .and_then(|x| x.as_array())
        .cloned()
        .unwrap_or_default();
    println!("--- zs_sources({label}): {} sources ---", sources.len());
    for s in &sources {
        let url = s.get("url").and_then(|x| x.as_str()).unwrap_or("");
        let short: String = url.chars().take(90).collect();
        println!(
            "  [{}] type={} quality={} url={}...",
            s.get("name").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("type").and_then(|x| x.as_str()).unwrap_or(""),
            s.get("quality").and_then(|x| x.as_str()).unwrap_or(""),
            short
        );
    }

    // Verify the first stream URL is actually reachable (HEAD-ish probe).
    if let Some(s) = sources.first() {
        let url = s.get("url").and_then(|x| x.as_str()).unwrap_or("");
        println!("--- probing {url} ---");
        match ureq::get(url)
            .set(
                "User-Agent",
                "Mozilla/5.0 (Windows NT 10.0; Win64; x64) AppleWebKit/537.36 (KHTML, like Gecko) Chrome/120.0.0.0 Safari/537.36",
            )
            .set("Referer", "https://videoxxx.sex/")
            .timeout(std::time::Duration::from_secs(15))
            .call()
        {
            Ok(resp) => println!(
                "probe status={} content-type={} content-length={:?}",
                resp.status(),
                resp.content_type(),
                resp.header("Content-Length")
            ),
            Err(e) => println!("probe ERROR: {e}"),
        }
    }
}
