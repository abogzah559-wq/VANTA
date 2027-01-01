//! The island and Discord (`04` S4): the voice channel the user is in, who
//! is in it and who speaks, the microphone's and the headphones' switches,
//! and their direct messages, over the pipe the Discord app keeps on this
//! PC (its local RPC).
//!
//! Discord lets an application speak with it only when its owner, or
//! someone they named a tester, uses it. So VANTA has none of its own: the
//! user makes one in Discord's developer portal and gives its Client ID;
//! Discord then asks them once, in a window of its own, whether it may.
//! What that gives is kept in Windows' Credential Manager ([`vault`]) and
//! written nowhere else, not in the settings and not in the log.
//!
//! [`client`] is the thread that talks; [`call`] makes what Discord says
//! into what the island shows; [`wire`] and [`pipe`] are how it is said;
//! [`sign_in`] is the sign-in; [`web`] is the little that goes over the
//! network; [`pictures`] are the people's.

pub mod call;
pub mod client;
pub mod pictures;
pub mod pipe;
pub mod sign_in;
pub mod vault;
pub mod web;
pub mod wire;
