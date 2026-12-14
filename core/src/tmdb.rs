use serde::{Deserialize, Serialize};
use std::time::Duration;

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase", default)]
pub struct Info {
    pub tid: u64,
    pub title: String,
    pub year: String,
    pub overview: String,
    pub poster: String,
    pub rating: f64,
    pub runtime: u32,
    pub genres: Vec<String>,
    /// Release date "YYYY-MM-DD" (first air date for TV)
    pub release: String,
}

fn agent() -> ureq::Agent {
    ureq::AgentBuilder::new().timeout(Duration::from_secs(25)).build()
}

fn get(key: &str, path: &str, query: &[(&str, &str)]) -> Result<serde_json::Value, String> {
    let mut r = agent().get(&format!("https://api.themoviedb.org/3/{path}")).query("api_key", key);
    for (k, v) in query {
        r = r.query(k, v);
    }
    // one retry for network hiccups (Wi-Fi); errors never include the URL, because it holds the API key
    let mut res = r.clone().call();
    if matches!(res, Err(ureq::Error::Transport(_))) {
        std::thread::sleep(Duration::from_secs(2));
        res = r.call();
    }
    match res {
        Ok(resp) => resp.into_json().map_err(|_| "TMDB sent an unreadable answer.".to_string()),
        Err(ureq::Error::Status(401, _)) => Err("TMDB rejected the API key.".into()),
        Err(ureq::Error::Status(429, _)) => Err("TMDB says too many requests. Wait a minute and press Rescan.".into()),
        Err(ureq::Error::Status(c, _)) => Err(format!("TMDB error {c}.")),
        Err(ureq::Error::Transport(t)) => Err(format!(
            "Cannot reach TMDB ({}). Check the internet connection; details fill in on the next Rescan.",
            t.message().map_or_else(|| t.kind().to_string(), |m| m.chars().take(80).collect())
        )),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn errors_hide_the_key() {
        // nothing listens on port 9: a transport error
        let r = ureq::AgentBuilder::new().timeout(std::time::Duration::from_secs(2)).build().get("http://127.0.0.1:9/x").query("api_key", "SECRET123");
        let e = match r.call() { Err(ureq::Error::Transport(t)) => format!("{}", t.message().map_or_else(|| t.kind().to_string(), |m| m.to_string())), _ => String::new() };
        assert!(!e.contains("SECRET123"), "{e}");
    }
}

/// Finds a movie (or a TV series when `tv`) on TMDB. Ok(None) when nothing matches.
pub fn lookup(key: &str, title: &str, year: &str, tv: bool) -> Result<Option<Info>, String> {
    let (kind, year_param, name, date) =
        if tv { ("tv", "first_air_date_year", "name", "first_air_date") } else { ("movie", "year", "title", "release_date") };
    let mut id = None;
    for y in [year, ""] {
        let mut q = vec![("query", title)];
        if !y.is_empty() {
            q.push((year_param, y));
        }
        let v = get(key, &format!("search/{kind}"), &q)?;
        id = v["results"][0]["id"].as_u64();
        if id.is_some() || year.is_empty() {
            break;
        }
    }
    let Some(id) = id else { return Ok(None) };
    let d = get(key, &format!("{kind}/{id}"), &[])?;
    let s = |k: &str| d[k].as_str().unwrap_or("").to_string();
    let runtime = d["runtime"].as_u64().or_else(|| d["episode_run_time"][0].as_u64()).unwrap_or(0) as u32;
    Ok(Some(Info {
        tid: id,
        title: s(name),
        year: s(date).chars().take(4).collect(),
        release: s(date),
        overview: s("overview"),
        poster: s("poster_path"),
        rating: d["vote_average"].as_f64().unwrap_or(0.0),
        runtime,
        genres: d["genres"]
            .as_array()
            .map(|a| a.iter().filter_map(|g| g["name"].as_str().map(String::from)).collect())
            .unwrap_or_default(),
    }))
}

/// Poster as a data URL (empty when there is none).
pub fn poster_data_url(poster: &str) -> Result<String, String> {
    use base64::Engine;
    if poster.is_empty() {
        return Ok(String::new());
    }
    let resp = agent()
        .get(&format!("https://image.tmdb.org/t/p/w342{poster}"))
        .call()
        .map_err(|e| e.to_string())?;
    let mut buf = Vec::new();
    std::io::Read::read_to_end(&mut resp.into_reader(), &mut buf).map_err(|e| e.to_string())?;
    Ok(format!("data:image/jpeg;base64,{}", base64::engine::general_purpose::STANDARD.encode(buf)))
}
