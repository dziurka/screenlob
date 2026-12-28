// SPDX-License-Identifier: GPL-3.0-only

//! The picture as an MP4 file without an end, for browsers without WebRTC.

use std::io::Write;
use std::net::TcpStream;
use std::sync::Arc;
use std::sync::mpsc::{Receiver, sync_channel};
use std::time::Duration;

use anyhow::Result;
use tracing::warn;

use super::http::write_response;
use super::viewer::{Film, Viewer, Way};
use super::{Server, Through, mp4};
use crate::media::{Codec, EncodedFrame};

impl Server {
    /// Answers with a film that never ends.
    pub(super) fn media(self: &Arc<Self>, mut stream: TcpStream) -> Result<()> {
        if self.settings.through == Through::Webrtc || !self.settings.codecs.contains(&Codec::H264)
        {
            return write_response(&mut stream, "404 Not Found", "text/plain", "");
        }
        warn!("SLOW ROUTE: the page plays the picture as a film, about a second late");
        let (frames, incoming) = sync_channel(8);
        let viewer = Arc::new(Viewer::new(Codec::H264, Way::Media(Film::new(frames))));
        self.admit(&viewer);
        let result = self.film(&mut stream, &viewer, &incoming);
        self.dismiss(&viewer);
        result
    }

    fn film(
        &self,
        stream: &mut TcpStream,
        viewer: &Viewer,
        incoming: &Receiver<EncodedFrame>,
    ) -> Result<()> {
        stream.set_nodelay(true)?;
        let mut muxer: Option<mp4::Muxer> = None;
        while !viewer.is_over() {
            let Ok(frame) = incoming.recv_timeout(Duration::from_millis(500)) else {
                continue;
            };
            let mut out = Vec::new();
            let muxer = match &mut muxer {
                Some(muxer) => muxer,
                None => {
                    let new = mp4::Muxer::new(&frame.data, self.settings.size, frame.captured)?;
                    write!(
                        out,
                        "HTTP/1.1 200 OK\r\nContent-Type: {}\r\nCache-Control: no-store\r\n\
                         Connection: close\r\n\r\n",
                        new.content_type()
                    )?;
                    out.extend(new.header());
                    muxer.insert(new)
                }
            };
            out.extend(muxer.fragment(&frame.data, frame.key_frame, frame.captured));
            stream.write_all(&out)?;
            viewer.film_written();
        }
        Ok(())
    }
}
