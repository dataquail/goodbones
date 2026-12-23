//! A small, strict HTTP/1.1 server over `std::net`, with `httparse` reading the head. It answers
//! `GET` and `HEAD`, one request a connection, and takes no body.
//!
//! It is ours, and not a crate's, for its bounds: how many connections there are, how long a
//! client has to say what it wants and to take the answer, and how much it may say.

pub mod head;
pub mod hosts;
pub mod routes;
pub mod server;
