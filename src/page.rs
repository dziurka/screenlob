//! Opens our page on a Cast device and keeps talking to it.
//!
//! With our own receiver app the page comes from the internet and talks to us over the Cast
//! connection. Without one, DashCast opens the page that `web` serves from this computer.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::Result;
use serde_json::json;

use crate::{cast, web};

/// What the page and we say to each other. Goes up when old pages cannot follow any more.
const VERSION: u32 = 1;

/// The page on the TV. Dropping it closes the page.
pub struct Page {
    app: cast::RunningApp,
    server: Arc<web::Server>,
    local: IpAddr,
    talk: Option<Talk>,
}

struct Talk {
    session: String,
    /// When to say hello again, until the page answers. It takes a while to load.
    hello: Option<Instant>,
}

impl Page {
    pub fn open(connection: cast::Connection, server: Arc<web::Server>) -> Result<Self> {
        let local = connection.local_ip();
        let (app, talk) = match cast::receiver() {
            Some(id) => {
                let talk = Talk {
                    session: format!("{:016x}", rand::random::<u64>()),
                    hello: Some(Instant::now()),
                };
                (connection.open_receiver(&id)?, Some(talk))
            }
            None => (connection.open_page(&server.address(local))?, None),
        };
        Ok(Self {
            app,
            server,
            local,
            talk,
        })
    }

    /// Answers the page. Returns an error once it is gone. Has to be called often.
    pub fn check(&mut self) -> Result<()> {
        let said = self.app.check()?;
        let Some(talk) = &mut self.talk else {
            return Ok(());
        };
        if !said.is_empty() {
            talk.hello = None;
        }
        for body in said {
            if let Some(reply) = self.server.respond(&body, self.local) {
                self.app.tell(&reply)?;
            }
        }
        if talk.hello.is_some_and(|at| at <= Instant::now()) {
            talk.hello = Some(Instant::now() + Duration::from_millis(500));
            self.app
                .tell(&json!({"type": "start", "version": VERSION, "session": talk.session}))?;
        }
        Ok(())
    }
}
