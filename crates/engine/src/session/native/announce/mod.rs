//! Adapted from librqbit-tracker-comms 9.1.0 (Apache-2.0, see LICENSE-APACHE).
//! https://github.com/ikatson/rqbit — report announce results before forwarding peers.
mod policy;
pub(super) mod preferences;
pub(super) use policy::{Retries, response_body};
mod tracker_comms;
mod tracker_comms_http;
mod tracker_comms_udp;
pub(super) use tracker_comms::*;
pub(super) use tracker_comms_udp::UdpTrackerClient;
