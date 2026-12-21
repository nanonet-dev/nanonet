//! Encoding for the `netem` queueing discipline.
//!
//! netem's `TCA_OPTIONS` payload starts with a raw `struct tc_netem_qopt`
//! followed by nested `TCA_NETEM_*` attributes. netlink-packet-route models
//! unknown options as nested attributes, so the payload is built by hand here.

use crate::config::LinkParams;

const TCA_NETEM_REORDER: u16 = 3;
const TCA_NETEM_CORRUPT: u16 = 4;
const TCA_NETEM_RATE: u16 = 6;
const TCA_NETEM_RATE64: u16 = 8;
const TCA_NETEM_LATENCY64: u16 = 10;
const TCA_NETEM_JITTER64: u16 = 11;

const DEFAULT_LIMIT: u32 = 1000;

const NETEM_SIZEOF_QOPT: usize = 24;
const NETEM_SIZEOF_CORRUPT: usize = 8;
const NETEM_SIZEOF_RATE: usize = 16;

pub(crate) fn options(params: &LinkParams) -> Vec<u8> {
    let mut payload = vec![0u8; NETEM_SIZEOF_QOPT];

    // The legacy fields are left at zero; 64-bit attributes carry the actual
    // delay/jitter so values are not limited by scheduler ticks.
    put_u32(
        &mut payload,
        4,
        params.max_queue_size.unwrap_or(DEFAULT_LIMIT),
    );
    put_u32(&mut payload, 8, params.loss.map(probability).unwrap_or(0));

    if let Some(delay) = params.delay {
        payload.extend(nla(
            TCA_NETEM_LATENCY64,
            &(delay.as_nanos().min(i64::MAX as u128) as i64).to_ne_bytes(),
        ));
    }
    if let Some(jitter) = params.jitter {
        payload.extend(nla(
            TCA_NETEM_JITTER64,
            &(jitter.as_nanos().min(i64::MAX as u128) as i64).to_ne_bytes(),
        ));
    }
    if let Some(reorder) = params.reorder {
        payload.extend(nla(TCA_NETEM_REORDER, &probability_pair(reorder)));
    }
    if let Some(corrupt) = params.corrupt {
        let mut value = vec![0u8; NETEM_SIZEOF_CORRUPT];
        put_u32(&mut value, 0, probability(corrupt));
        payload.extend(nla(TCA_NETEM_CORRUPT, &value));
    }
    if let Some(bandwidth_kbps) = params.bandwidth_kbps {
        let bytes_per_second = bandwidth_kbps.saturating_mul(1000) / 8;
        let mut rate = vec![0u8; NETEM_SIZEOF_RATE];
        put_u32(
            &mut rate,
            0,
            u32::try_from(bytes_per_second).unwrap_or(u32::MAX),
        );
        payload.extend(nla(TCA_NETEM_RATE, &rate));
        payload.extend(nla(TCA_NETEM_RATE64, &bytes_per_second.to_ne_bytes()));
    }

    payload
}

fn probability_pair(percent: f64) -> Vec<u8> {
    let mut value = vec![0u8; 8];
    put_u32(&mut value, 0, probability(percent));
    put_u32(&mut value, 4, 0);
    value
}

fn probability(percent: f64) -> u32 {
    let clamped = percent.clamp(0.0, 100.0);
    (clamped / 100.0 * f64::from(u32::MAX)) as u32
}

fn put_u32(buffer: &mut [u8], offset: usize, value: u32) {
    buffer[offset..offset + 4].copy_from_slice(&value.to_ne_bytes());
}

fn nla(kind: u16, value: &[u8]) -> Vec<u8> {
    let length = 4 + value.len();
    let padded = (length + 3) & !3;
    let mut buffer = vec![0u8; padded];
    buffer[0..2].copy_from_slice(&(length as u16).to_ne_bytes());
    buffer[2..4].copy_from_slice(&kind.to_ne_bytes());
    buffer[4..4 + value.len()].copy_from_slice(value);
    buffer
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use super::*;

    #[test]
    fn qopt_has_expected_size_and_limit() {
        let payload = options(&LinkParams::default());
        assert_eq!(payload.len(), NETEM_SIZEOF_QOPT);
        assert_eq!(u32::from_ne_bytes(payload[4..8].try_into().unwrap()), 1000);
        let params = LinkParams {
            max_queue_size: Some(77),
            ..LinkParams::default()
        };
        let payload = options(&params);
        assert_eq!(u32::from_ne_bytes(payload[4..8].try_into().unwrap()), 77);
    }

    #[test]
    fn delay_is_encoded_as_64_bit_nanoseconds() {
        let params = LinkParams {
            delay: Some(Duration::from_millis(5)),
            jitter: Some(Duration::from_millis(1)),
            ..LinkParams::default()
        };
        let payload = options(&params);
        assert!(payload.len() > NETEM_SIZEOF_QOPT);
        assert!(find_nla(&payload, TCA_NETEM_LATENCY64));
        assert!(find_nla(&payload, TCA_NETEM_JITTER64));
    }

    #[test]
    fn loss_is_scaled_to_u32() {
        assert_eq!(probability(0.0), 0);
        assert_eq!(probability(100.0), u32::MAX);
        assert!(probability(1.0) > 42_000_000);
    }

    fn find_nla(payload: &[u8], kind: u16) -> bool {
        let mut offset = NETEM_SIZEOF_QOPT;
        while offset + 4 <= payload.len() {
            let length = u16::from_ne_bytes([payload[offset], payload[offset + 1]]) as usize;
            let found = u16::from_ne_bytes([payload[offset + 2], payload[offset + 3]]) & 0x3fff;
            if found == kind {
                return true;
            }
            if length < 4 {
                break;
            }
            offset += (length + 3) & !3;
        }
        false
    }
}
