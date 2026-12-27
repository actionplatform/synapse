use std::collections::HashMap;
use std::io::Read;
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::{Duration, Instant};

use reqwest::blocking::Client;
use reqwest::redirect::Policy;
use reqwest::{StatusCode, Url};

const GITHUB: &str = "https://raw.githubusercontent.com";
const FILE_TIME: Duration = Duration::from_secs(10);
const FRESH: Duration = Duration::from_secs(60);
const MAX_FILE: usize = 1 << 20;
const MAX_HELD: usize = 1 << 24;

struct Held {
    text: Option<String>,
    at: Instant,
}

impl Held {
    fn size(&self) -> usize {
        self.text.as_ref().map_or(0, String::len)
    }
}

/// Reads files of public repositories on GitHub and keeps them for a minute.
///
/// It holds a blocking client: create, use and drop it outside of an asynchronous task.
pub struct Files {
    base: Url,
    http: Client,
    held: Mutex<HashMap<Url, Held>>,
}

impl Files {
    pub fn github() -> Self {
        Self::at(GITHUB)
    }

    fn at(base: &str) -> Self {
        let http = Client::builder().timeout(FILE_TIME).redirect(Policy::none()).build().expect("an HTTP client");

        Self {
            base: Url::parse(base).expect("an address"),
            http,
            held: Mutex::default(),
        }
    }

    /// The text of a file, or nothing when it does not exist or the repository is private.
    pub fn read(&self, repository: &str, reference: &str, path: &str, until: Instant) -> Result<Option<String>, String> {
        let url = self.address(repository, reference, path)?;

        if let Some(held) = self.lock().get(&url).filter(|held| held.at.elapsed() < FRESH) {
            return Ok(held.text.clone());
        }

        let left = until.saturating_duration_since(Instant::now());

        if left.is_zero() {
            return Err("GitHub took too long to give the files of the pipeline".into());
        }

        let text = self.fetch(&url, left.min(FILE_TIME))?;

        self.keep(url, text.clone());

        Ok(text)
    }

    fn address(&self, repository: &str, reference: &str, path: &str) -> Result<Url, String> {
        let parts = [repository, reference, path].into_iter().flat_map(|part| part.split('/'));
        let mut url = self.base.clone();

        if parts.clone().any(|part| matches!(part, "" | "." | "..")) {
            return Err(format!("\"{path}\" is not the path of a file"));
        }

        url.path_segments_mut().expect("an HTTP address").extend(parts);

        Ok(url)
    }

    fn fetch(&self, url: &Url, time: Duration) -> Result<Option<String>, String> {
        let lost = |_| format!("GitHub did not give {url}");
        let response = self.http.get(url.clone()).timeout(time).send().map_err(lost)?;

        match response.status() {
            StatusCode::NOT_FOUND => return Ok(None),
            StatusCode::OK => {}
            status => return Err(format!("GitHub answered {} for {url}", status.as_u16())),
        }

        let mut bytes = Vec::new();

        response.take(MAX_FILE as u64 + 1).read_to_end(&mut bytes).map_err(|_| format!("GitHub did not give {url}"))?;

        if bytes.len() > MAX_FILE {
            return Err(format!("{url} is too large"));
        }

        Ok(Some(String::from_utf8_lossy(&bytes).into_owned()))
    }

    fn keep(&self, url: Url, text: Option<String>) {
        let mut held = self.lock();

        held.retain(|_, file| file.at.elapsed() < FRESH);

        let size: usize = held.iter().map(|(url, file)| url.as_str().len() + file.size()).sum();

        if size > MAX_HELD {
            held.clear();
        }

        held.insert(
            url,
            Held {
                text,
                at: Instant::now(),
            },
        );
    }

    fn lock(&self) -> MutexGuard<'_, HashMap<Url, Held>> {
        self.held.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

#[cfg(test)]
mod tests {
    use std::io::{BufRead, BufReader, Write};
    use std::net::TcpListener;
    use std::sync::mpsc::{channel, Receiver};
    use std::thread;

    use super::*;

    fn serve(answers: Vec<&'static str>) -> (Files, Receiver<String>) {
        let listener = TcpListener::bind("127.0.0.1:0").unwrap();
        let files = Files::at(&format!("http://{}", listener.local_addr().unwrap()));
        let (send, asked) = channel();

        thread::spawn(move || {
            for answer in answers {
                let (mut stream, _) = listener.accept().unwrap();
                let mut lines = BufReader::new(stream.try_clone().unwrap()).lines().map(Result::unwrap);

                send.send(lines.next().unwrap()).unwrap();
                lines.find(String::is_empty);
                write!(stream, "HTTP/1.1 {answer}").unwrap();
            }
        });

        (files, asked)
    }

    fn soon() -> Instant {
        Instant::now() + Duration::from_secs(5)
    }

    #[test]
    fn reads_a_file_once_and_escapes_its_path() {
        let (files, asked) = serve(vec!["200 OK\r\ncontent-length: 2\r\nconnection: close\r\n\r\nok"]);

        for _ in 0..2 {
            assert_eq!(files.read("a/b", "feature/x", "my dir/c#.yml", soon()), Ok(Some("ok".into())));
        }

        assert_eq!(asked.recv().unwrap(), "GET /a/b/feature/x/my%20dir/c%23.yml HTTP/1.1");
    }

    #[test]
    fn tells_a_missing_file_from_a_failure() {
        let empty = "\r\ncontent-length: 0\r\nconnection: close\r\n\r\n";
        let missing: &'static str = Box::leak(format!("404 Not Found{empty}").into_boxed_str());
        let moved: &'static str = Box::leak(format!("302 Found\r\nlocation: http://127.0.0.1:1/{empty}").into_boxed_str());
        let (files, _asked) = serve(vec![missing, moved]);

        assert_eq!(files.read("a/b", "HEAD", "c", soon()), Ok(None));
        assert!(files.read("a/b", "HEAD", "d", soon()).unwrap_err().contains("302"));
    }

    #[test]
    fn stays_inside_the_repository_and_the_time() {
        let files = Files::at("http://127.0.0.1:1");

        assert!(files.read("a/b", "HEAD", "../../c/d", soon()).unwrap_err().contains("not the path"));
        assert!(files.read("a/b", "HEAD", "c", Instant::now()).unwrap_err().contains("too long"));
    }
}
