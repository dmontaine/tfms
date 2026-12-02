// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! One connection, whatever carries it: the Unix socket or a loopback TCP port.

use std::io::{self, Read, Write};
use std::net::TcpStream;
use std::os::unix::net::UnixStream;
use std::time::Duration;

pub trait Conn: Read + Write + Send + 'static {
    fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()>;
    fn set_write_timeout(&self, d: Option<Duration>) -> io::Result<()>;
    fn try_clone_conn(&self) -> io::Result<Box<dyn Conn>>;
    fn shutdown_both(&self);
    /// The descriptor of the socket (for asking, without reading, whether the other side has closed).
    fn raw_fd(&self) -> Option<i32> {
        None
    }
    fn is_unix(&self) -> bool;
    fn peer_text(&self) -> String;
    /// The kernel's record of the peer's user id (Unix sockets only).
    fn peer_uid(&self) -> Option<u32> {
        None
    }
    /// True when the connection was accepted on the administration socket.
    fn admin_channel(&self) -> bool {
        false
    }
    /// True while the other side has not closed (a short non-blocking read).
    fn peer_open(&mut self) -> bool {
        let _ = self.set_read_timeout(Some(Duration::from_millis(1)));
        let mut b = [0u8; 64];
        match self.read(&mut b) {
            Ok(0) => false,
            Ok(_) => true,
            Err(e) => matches!(e.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut | io::ErrorKind::Interrupted),
        }
    }
}

impl Conn for UnixStream {
    fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        UnixStream::set_read_timeout(self, d)
    }
    fn set_write_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        UnixStream::set_write_timeout(self, d)
    }
    fn try_clone_conn(&self) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn shutdown_both(&self) {
        let _ = self.shutdown(std::net::Shutdown::Both);
    }
    fn raw_fd(&self) -> Option<i32> {
        Some(std::os::unix::io::AsRawFd::as_raw_fd(self))
    }
    fn is_unix(&self) -> bool {
        true
    }
    fn peer_text(&self) -> String {
        "unix".to_string()
    }
    fn peer_uid(&self) -> Option<u32> {
        oslayer::peer_uid(self)
    }
}

/// A connection accepted on the administration socket.
pub struct AdminUnix(pub UnixStream);

impl Read for AdminUnix {
    fn read(&mut self, b: &mut [u8]) -> io::Result<usize> {
        self.0.read(b)
    }
}

impl Write for AdminUnix {
    fn write(&mut self, b: &[u8]) -> io::Result<usize> {
        self.0.write(b)
    }
    fn flush(&mut self) -> io::Result<()> {
        self.0.flush()
    }
}

impl Conn for AdminUnix {
    fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        self.0.set_read_timeout(d)
    }
    fn set_write_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        self.0.set_write_timeout(d)
    }
    fn try_clone_conn(&self) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(AdminUnix(self.0.try_clone()?)))
    }
    fn shutdown_both(&self) {
        let _ = self.0.shutdown(std::net::Shutdown::Both);
    }
    fn raw_fd(&self) -> Option<i32> {
        Some(std::os::unix::io::AsRawFd::as_raw_fd(&self.0))
    }
    fn is_unix(&self) -> bool {
        true
    }
    fn peer_text(&self) -> String {
        "unix".to_string()
    }
    fn peer_uid(&self) -> Option<u32> {
        oslayer::peer_uid(&self.0)
    }
    fn admin_channel(&self) -> bool {
        true
    }
}

impl Conn for TcpStream {
    fn set_read_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        TcpStream::set_read_timeout(self, d)
    }
    fn set_write_timeout(&self, d: Option<Duration>) -> io::Result<()> {
        TcpStream::set_write_timeout(self, d)
    }
    fn try_clone_conn(&self) -> io::Result<Box<dyn Conn>> {
        Ok(Box::new(self.try_clone()?))
    }
    fn shutdown_both(&self) {
        let _ = self.shutdown(std::net::Shutdown::Both);
    }
    fn raw_fd(&self) -> Option<i32> {
        Some(std::os::unix::io::AsRawFd::as_raw_fd(self))
    }
    fn is_unix(&self) -> bool {
        false
    }
    fn peer_text(&self) -> String {
        self.peer_addr().map(|a| a.ip().to_string()).unwrap_or_else(|_| "unknown".to_string())
    }
}
