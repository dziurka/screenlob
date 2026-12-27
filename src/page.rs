// SPDX-License-Identifier: GPL-3.0-only

//! Opens our page on a Cast device and keeps talking to it.
//!
//! With our own receiver app the page comes from the internet and talks to us over the Cast
//! connection. Without one, DashCast opens the page that `web` serves from this computer.

use std::net::IpAddr;
use std::sync::Arc;
use std::time::{Duration, Instant};

use anyhow::{Result, ensure};
use serde_json::json;
use tracing::info;

use crate::cast::{self, Receiver};
use crate::web;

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
    /// Whether the app was started anew because its page belonged to somebody else.
    restarted: bool,
    /// When to say hello again, until the page answers. It takes a while to load.
    hello: Option<Instant>,
}

impl Page {
    pub fn open(
        connection: cast::Connection,
        receiver: &Receiver,
        server: Arc<web::Server>,
    ) -> Result<Self> {
        let local = connection.local_ip();
        let (app, talk) = match receiver {
            Receiver::Ours(id) => {
                let talk = Talk {
                    session: format!("{:016x}", rand::random::<u64>()),
                    restarted: false,
                    hello: Some(Instant::now()),
                };
                (connection.open_receiver(id)?, Some(talk))
            }
            Receiver::DashCast => (connection.open_page(&server.address(local))?, None),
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
            // A page that some other computer left behind, or one from before a crash.
            if body["type"] == "busy" {
                ensure!(!talk.restarted, "the page on the TV does not listen to us");
                info!("starting the app on the TV anew");
                talk.restarted = true;
                self.app.restart()?;
                talk.hello = Some(Instant::now());
                break;
            }
            if let Some(reply) = self.server.respond(&body, self.local) {
                self.app.tell(&reply)?;
            }
        }
        if talk.hello.is_some_and(|at| at <= Instant::now()) {
            talk.hello = Some(Instant::now() + Duration::from_millis(500));
            self.app.tell(&json!({
                "type": "start",
                "version": VERSION,
                "session": talk.session,
                "sender": self.app.sender(),
                "secret": self.server.secret(),
            }))?;
        }
        Ok(())
    }
}
