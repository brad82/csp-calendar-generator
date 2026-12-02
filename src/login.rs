//! Logged-in session on the CSP Roster site. ureq keeps the PHPSESSID cookie
//! and follows redirects. The cookie is saved to a file so later runs can reuse
//! the session instead of logging in again.

use std::cell::Cell;
use std::fs;
use std::path::PathBuf;

use anyhow::{Result, bail};
use ureq::http::Uri;
use ureq::{Agent, Cookie};

const UA: &str = "Mozilla/5.0 (Macintosh; Intel Mac OS X 10_15_7) csp-ical";

pub struct Session {
    agent: Agent,
    base: String,
    user: String,
    pass: String,
    cookie_file: PathBuf,
    /// Logged in during this run, so a login page means bad credentials, not a stale cookie.
    fresh: Cell<bool>,
}

pub fn is_login_page(html: &str) -> bool {
    html.contains(r#"name="inm""#)
}

impl Session {
    /// Reuse the saved session cookie if there is one, otherwise log in.
    pub fn open(base: &str, user: &str, pass: &str, cookie_file: PathBuf) -> Result<Self> {
        let agent: Agent = Agent::config_builder().user_agent(UA).build().into();
        let s = Session {
            agent,
            base: base.to_string(),
            user: user.to_string(),
            pass: pass.to_string(),
            cookie_file,
            fresh: Cell::new(false),
        };
        if !s.load_cookies() {
            s.login()?;
        }
        Ok(s)
    }

    fn login(&self) -> Result<()> {
        self.agent.cookie_jar_lock().clear();
        self.fetch("login.php")?; // start a session
        let html = self
            .agent
            .post(&self.url("login_.php"))
            .send_form([
                ("login", self.user.as_str()),
                ("cboid", "8"),
                ("inm", self.pass.as_str()),
                ("submitbutton", "  Login  "),
            ])?
            .body_mut()
            .read_to_string()?;
        if is_login_page(&html) {
            bail!("login failed: check CSP_LOGIN / CSP_PASSWORD");
        }
        self.fresh.set(true);
        self.save_cookies();
        Ok(())
    }

    /// GET a page, logging in again once if the saved session has expired.
    pub fn get(&self, path: &str) -> Result<String> {
        let html = self.fetch(path)?;
        if is_login_page(&html) && !self.fresh.get() {
            self.login()?;
            return self.fetch(path);
        }
        Ok(html)
    }

    fn fetch(&self, path: &str) -> Result<String> {
        Ok(self.agent.get(&self.url(path)).call()?.body_mut().read_to_string()?)
    }

    fn url(&self, path: &str) -> String {
        format!("{}/{path}", self.base)
    }

    /// Load `name=value` lines from the cookie file. False if nothing usable was loaded.
    fn load_cookies(&self) -> bool {
        let (Ok(text), Ok(uri)) = (fs::read_to_string(&self.cookie_file), self.base.parse::<Uri>()) else {
            return false;
        };
        let mut jar = self.agent.cookie_jar_lock();
        let mut loaded = false;
        for line in text.lines().map(str::trim).filter(|l| l.contains('=')) {
            if let Ok(c) = Cookie::parse(line.to_string(), &uri) {
                loaded |= jar.insert(c, &uri).is_ok();
            }
        }
        loaded
    }

    /// Save cookies as `name=value` lines. ureq's save_json skips session cookies like PHPSESSID.
    fn save_cookies(&self) {
        let text: String =
            self.agent.cookie_jar_lock().iter().map(|c| format!("{}={}\n", c.name(), c.value())).collect();
        if let Err(e) = write_private(&self.cookie_file, &text) {
            eprintln!("warning: could not save session cookie to {}: {e}", self.cookie_file.display());
        }
    }
}

/// Write a file only the current user can read: it holds a live session.
fn write_private(path: &PathBuf, text: &str) -> std::io::Result<()> {
    if let Some(dir) = path.parent() {
        fs::create_dir_all(dir)?;
    }
    let mut opts = fs::OpenOptions::new();
    opts.write(true).create(true).truncate(true);
    #[cfg(unix)]
    std::os::unix::fs::OpenOptionsExt::mode(&mut opts, 0o600);
    std::io::Write::write_all(&mut opts.open(path)?, text.as_bytes())
}
