//! TomOS Display Manager (TDM)
//!
//! A small greetd greeter written in Rust. The non-GUI parts live in this
//! library so they can be unit-tested without a display:
//!
//! * [`config`]  – `/etc/tdm/greeter.conf` parsing
//! * [`session`] – Wayland / X11 desktop-entry discovery
//! * [`users`]   – human account discovery through NSS, and SSSD domains
//! * [`pam_stack`] – what a PAM service reaches, includes followed
//! * [`state`]   – remembered last user and session
//! * [`greetd`]  – the greetd JSON IPC protocol and login conversation
//! * [`power`]   – suspend / restart / shut down through logind and polkit
//! * [`style`]   – scaling the theme CSS for HiDPI screens
//! * [`i18n`]    – optional translations of the user-visible strings
//! * [`twofa`]   – enrolling a TOTP secret for the second factor

pub mod config;
pub mod greetd;
pub mod i18n;
pub mod pam_stack;
pub mod power;
pub mod session;
pub mod state;
pub mod style;
pub mod twofa;
pub mod users;

pub const VERSION: &str = env!("CARGO_PKG_VERSION");
