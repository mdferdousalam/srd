//! VideoToolbox emits length-prefixed NAL units; WebRTC wants Annex B.

const START: [u8; 4] = [0, 0, 0, 1];

pub fn to_annex_b(avcc: &[u8], parameter_sets: &[Vec<u8>]) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity(avcc.len() + 128);
    for ps in parameter_sets {
        out.extend_from_slice(&START);
        out.extend_from_slice(ps);
    }
    let mut rest = avcc;
    while !rest.is_empty() {
        let (len, tail) = rest.split_first_chunk::<4>()?;
        let len = u32::from_be_bytes(*len) as usize;
        let nal = tail.get(..len)?;
        out.extend_from_slice(&START);
        out.extend_from_slice(nal);
        rest = &tail[len..];
    }
    Some(out)
}

#[cfg(test)]
mod tests {
    use super::to_annex_b;

    #[test]
    fn converts_and_prepends_parameter_sets() {
        let avcc = [0, 0, 0, 2, 0x65, 1, 0, 0, 0, 1, 0x41];
        let out = to_annex_b(&avcc, &[vec![0x67], vec![0x68]]).unwrap();
        assert_eq!(
            out,
            [
                0, 0, 0, 1, 0x67, 0, 0, 0, 1, 0x68, 0, 0, 0, 1, 0x65, 1, 0, 0, 0, 1, 0x41
            ]
        );
    }

    #[test]
    fn rejects_truncated_input() {
        assert!(to_annex_b(&[0, 0, 0, 9, 1], &[]).is_none());
        assert!(to_annex_b(&[0, 0], &[]).is_none());
    }
}
