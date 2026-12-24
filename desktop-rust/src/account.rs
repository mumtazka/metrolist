use crate::catalog::{Track, valid_id};
use base64::{Engine, engine::general_purpose::URL_SAFE_NO_PAD};
use serde::Deserialize;
use serde_json::Value;
use sha2::{Digest, Sha256};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, TcpListener, TcpStream},
    path::PathBuf,
    time::{Duration, Instant},
};
use url::Url;

#[derive(Deserialize)]
struct Config {
    installed: DesktopClient,
}

#[derive(Deserialize)]
struct DesktopClient {
    client_id: String,
    client_secret: String,
}

pub struct Account {
    pub name: String,
    pub playlists: Vec<(String, String)>,
    token: String,
}

pub fn sign_in(agent: &ureq::Agent) -> Result<Account, String> {
    let path = std::env::var_os("METROLIST_GOOGLE_OAUTH_CONFIG")
        .map(PathBuf::from)
        .or_else(|| {
            let key = if cfg!(windows) { "USERPROFILE" } else { "HOME" };
            std::env::var_os(key)
                .map(|home| PathBuf::from(home).join(".metrolist/google-oauth-client.json"))
        })
        .ok_or("Set METROLIST_GOOGLE_OAUTH_CONFIG to your Desktop OAuth JSON.")?;
    let bytes = std::fs::read(path)
        .map_err(|_| "Desktop OAuth JSON not found. Set METROLIST_GOOGLE_OAUTH_CONFIG.")?;
    let Config { installed } =
        serde_json::from_slice(&bytes).map_err(|_| "Invalid Desktop OAuth JSON.")?;
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))
        .map_err(|_| "Could not start the login callback.")?;
    listener
        .set_nonblocking(true)
        .map_err(|_| "Could not configure the login callback.")?;
    let authority = listener
        .local_addr()
        .map_err(|_| "Could not read the callback address.")?
        .to_string();
    let redirect = format!("http://{authority}/oauth/callback");
    let state = nonce()?;
    let verifier = nonce()?;
    let challenge = URL_SAFE_NO_PAD.encode(Sha256::digest(verifier.as_bytes()));
    let authorize = Url::parse_with_params(
        "https://accounts.google.com/o/oauth2/v2/auth",
        [
            ("client_id", installed.client_id.as_str()),
            ("redirect_uri", &redirect),
            ("response_type", "code"),
            ("scope", "https://www.googleapis.com/auth/youtube.readonly"),
            ("state", &state),
            ("code_challenge", &challenge),
            ("code_challenge_method", "S256"),
            ("prompt", "select_account"),
        ],
    )
    .map_err(|_| "Could not create the Google login URL.")?;
    open::that_detached(authorize.as_str()).map_err(|_| "Could not open the default browser.")?;
    let deadline = Instant::now() + Duration::from_secs(180);
    let code = loop {
        if Instant::now() >= deadline {
            return Err("Google sign-in timed out.".into());
        }
        match listener.accept() {
            Ok((stream, _)) => {
                if let Some(code) = callback(stream, &redirect, &state) {
                    break code?;
                }
            }
            Err(err) if err.kind() == std::io::ErrorKind::WouldBlock => {
                std::thread::sleep(Duration::from_millis(80))
            }
            Err(_) => return Err("Google login callback failed.".into()),
        }
    };

    let token: Value = agent
        .post("https://oauth2.googleapis.com/token")
        .send_form(&[
            ("client_id", &installed.client_id),
            ("client_secret", &installed.client_secret),
            ("code", &code),
            ("code_verifier", &verifier),
            ("redirect_uri", &redirect),
            ("grant_type", "authorization_code"),
        ])
        .map_err(|_| "Google declined the authorization code.")?
        .into_json()
        .map_err(|_| "Could not read the Google session.")?;
    let token = token["access_token"]
        .as_str()
        .ok_or("Google did not return a session.")?;
    let channels = pages(agent, token, "channels", ("mine", "true"))?;
    let name = channels
        .first()
        .and_then(|channel| channel.pointer("/snippet/title"))
        .and_then(Value::as_str)
        .ok_or("This account has no YouTube channel.")?
        .to_owned();
    let playlists = pages(agent, token, "playlists", ("mine", "true"))?
        .into_iter()
        .filter_map(|playlist| {
            Some((
                playlist["id"].as_str()?.to_owned(),
                playlist.pointer("/snippet/title")?.as_str()?.to_owned(),
            ))
        })
        .collect();
    Ok(Account {
        name,
        playlists,
        token: token.into(),
    })
}

impl Account {
    pub fn tracks(&self, agent: &ureq::Agent, id: &str) -> Result<Vec<Track>, String> {
        Ok(
            pages(agent, &self.token, "playlistItems", ("playlistId", id))?
                .into_iter()
                .filter_map(|item| {
                    let snippet = item.get("snippet")?;
                    let id = snippet.pointer("/resourceId/videoId")?.as_str()?;
                    valid_id(id).then_some(())?;
                    Some(Track {
                        content: Default::default(),
                        id: id.into(),
                        title: snippet["title"].as_str()?.into(),
                        artist: snippet["videoOwnerChannelTitle"]
                            .as_str()
                            .unwrap_or_default()
                            .into(),
                        album: None,
                        duration_ms: None,
                        artwork: [
                            "/thumbnails/high/url",
                            "/thumbnails/medium/url",
                            "/thumbnails/default/url",
                        ]
                        .iter()
                        .find_map(|path| snippet.pointer(path).and_then(Value::as_str))
                        .map(str::to_owned),
                    })
                })
                .collect(),
        )
    }
}

fn pages(
    agent: &ureq::Agent,
    token: &str,
    resource: &str,
    filter: (&str, &str),
) -> Result<Vec<Value>, String> {
    let endpoint = format!("https://www.googleapis.com/youtube/v3/{resource}");
    let mut page = String::new();
    let mut output = Vec::new();
    for _ in 0..100 {
        let mut request = agent
            .get(&endpoint)
            .set("Authorization", &format!("Bearer {token}"))
            .query("part", "snippet")
            .query("maxResults", "50")
            .query(filter.0, filter.1);
        if !page.is_empty() {
            request = request.query("pageToken", &page);
        }
        let mut response: Value = request
            .call()
            .map_err(|error| match error {
                ureq::Error::Status(401, _) => {
                    "Google session expired. Sign out, then sign in again.".to_owned()
                }
                ureq::Error::Status(status, _) => {
                    format!("YouTube Data API returned HTTP {status}.")
                }
                _ => "Could not connect to YouTube Data API.".into(),
            })?
            .into_json()
            .map_err(|_| "Invalid YouTube Data API response.")?;
        if let Some(items) = response["items"].as_array_mut() {
            output.append(items);
        }
        match response["nextPageToken"].as_str() {
            None => return Ok(output),
            Some(next) if next != page && output.len() < 5000 => page = next.into(),
            _ => return Err("YouTube returned an invalid or oversized playlist.".into()),
        }
    }
    Err("YouTube returned too many pages.".into())
}

fn nonce() -> Result<String, String> {
    let mut bytes = [0_u8; 32];
    getrandom::fill(&mut bytes).map_err(|_| "Could not create the OAuth verifier.")?;
    Ok(URL_SAFE_NO_PAD.encode(bytes))
}

fn callback(mut stream: TcpStream, redirect: &str, state: &str) -> Option<Result<String, String>> {
    stream.set_read_timeout(Some(Duration::from_secs(1))).ok()?;
    stream
        .set_write_timeout(Some(Duration::from_secs(1)))
        .ok()?;
    let mut line = String::new();
    BufReader::new(&stream)
        .take(4096)
        .read_line(&mut line)
        .ok()?;
    let mut parts = line.split_whitespace();
    let valid = if parts.next() == Some("GET") {
        parts
            .next()
            .and_then(|target| parse_callback(target, redirect, state))
    } else {
        None
    };
    let (status, body) = match &valid {
        Some(Ok(_)) => ("200 OK", "Authorization received. Return to Metrolist."),
        Some(Err(_)) => ("200 OK", "Authorization was declined. Return to Metrolist."),
        None => ("400 Bad Request", "Invalid callback."),
    };
    let _ = write!(
        stream,
        "HTTP/1.1 {status}\r\nContent-Type: text/plain; charset=utf-8\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    );
    valid
}

fn parse_callback(target: &str, redirect: &str, state: &str) -> Option<Result<String, String>> {
    let (path, query) = target.split_once('?')?;
    if path != "/oauth/callback" {
        return None;
    }
    let url = Url::parse(&format!("{redirect}?{query}")).ok()?;
    let pairs: Vec<_> = url.query_pairs().collect();
    let field = |key| {
        let mut values = pairs
            .iter()
            .filter(|(name, _)| name == key)
            .map(|(_, value)| value.as_ref());
        let value = values.next()?;
        values.next().is_none().then_some(value)
    };
    if field("state")? != state {
        return None;
    }
    if field("error").is_some() {
        return Some(Err("Google authorization was declined.".into()));
    }
    field("code")
        .filter(|code| !code.is_empty())
        .map(|code| Ok(code.into()))
}

#[cfg(test)]
mod tests {
    use super::parse_callback;

    #[test]
    fn callback_requires_expected_path_and_single_matching_state() {
        let redirect = "http://127.0.0.1:42001/oauth/callback";
        assert_eq!(
            parse_callback("/oauth/callback?state=abc&code=ok", redirect, "abc"),
            Some(Ok("ok".into()))
        );
        for target in [
            "/?state=abc&code=ok",
            "/oauth/callback?state=invalid&code=ok",
            "/oauth/callback?state=abc&state=abc&code=ok",
            "/oauth/callback?state=abc&code=a&code=b",
        ] {
            assert!(parse_callback(target, redirect, "abc").is_none());
        }
    }
}
