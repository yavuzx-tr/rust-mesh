//! H.264 bitstream helpers: Annex-B ⇄ AVCC conversion and parameter-set extraction.

/// NAL unit type of an H.264 NAL (lower 5 bits of the header byte).
pub fn nal_type(nal: &[u8]) -> u8 {
    nal.first().map(|b| b & 0x1f).unwrap_or(0)
}

/// Split an Annex-B stream (`00 00 01` / `00 00 00 01` start codes) into NAL units.
pub fn split_annexb(data: &[u8]) -> Vec<&[u8]> {
    let mut starts = Vec::new();
    let mut i = 0;
    while i + 3 <= data.len() {
        if data[i] == 0 && data[i + 1] == 0 && data[i + 2] == 1 {
            starts.push(i + 3);
            i += 3;
        } else {
            i += 1;
        }
    }
    let mut out = Vec::with_capacity(starts.len());
    for (k, &s) in starts.iter().enumerate() {
        let mut end = if k + 1 < starts.len() { starts[k + 1] - 3 } else { data.len() };
        while end > s && data[end - 1] == 0 {
            end -= 1;
        }
        if end > s {
            out.push(&data[s..end]);
        }
    }
    out
}

/// Convert AVCC (4-byte big-endian length prefixes) to Annex-B.
pub fn avcc_to_annexb(data: &[u8], out: &mut Vec<u8>) {
    let mut i = 0;
    while i + 4 <= data.len() {
        let len = u32::from_be_bytes([data[i], data[i + 1], data[i + 2], data[i + 3]]) as usize;
        i += 4;
        if i + len > data.len() {
            break;
        }
        out.extend_from_slice(&[0, 0, 0, 1]);
        out.extend_from_slice(&data[i..i + len]);
        i += len;
    }
}

/// Convert NAL units to an AVCC sample, skipping SPS/PPS (which live in the `avcC` box).
pub fn nals_to_avcc(nals: &[&[u8]]) -> Vec<u8> {
    let mut out = Vec::new();
    for nal in nals.iter().filter(|n| !matches!(nal_type(n), 7 | 8)) {
        out.extend_from_slice(&(nal.len() as u32).to_be_bytes());
        out.extend_from_slice(nal);
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn annexb_avcc_roundtrip() {
        let stream = [0, 0, 0, 1, 0x67, 1, 2, 0, 0, 1, 0x68, 3, 0, 0, 0, 1, 0x65, 9, 9];
        let nals = split_annexb(&stream);
        assert_eq!(nals.len(), 3);
        assert_eq!(nal_type(nals[0]), 7);
        assert_eq!(nal_type(nals[2]), 5);
        let avcc = nals_to_avcc(&nals);
        let mut back = Vec::new();
        avcc_to_annexb(&avcc, &mut back);
        assert_eq!(back, vec![0, 0, 0, 1, 0x65, 9, 9]);
    }
}
