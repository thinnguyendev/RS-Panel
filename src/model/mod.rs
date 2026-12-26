//! Model layer: entities, persistence and integrations with the host OS
//! (Nginx, acme.sh, systemd, Docker, databases). Nothing here knows about
//! HTTP, JSON request shapes or the web UI.

pub mod access;
pub mod alerts;
pub mod auth;
pub mod backup;
pub mod caddy;
pub mod cloudflare;
pub mod cmd;
pub mod config;
pub mod cron;
pub mod databases;
pub mod db;
pub mod dns;
pub mod docker;
pub mod err;
pub mod files;
pub mod firewall;
pub mod ftp;
pub mod gateway;
pub mod gdrive;
pub mod guard;
pub mod host;
pub mod hosting;
pub mod isolate;
pub mod jobs;
pub mod logs;
pub mod mail;
pub mod monitor;
pub mod node;
pub mod pages;
pub mod passkey;
pub mod plugins;
pub mod prefs;
pub mod realtime;
pub mod rootmode;
pub mod schedule;
pub mod security;
pub mod services;
pub mod ssl;
pub mod software;
pub mod sshkeys;
pub mod sysmon;
pub mod terminal;
pub mod traffic;
pub mod wordpress;
