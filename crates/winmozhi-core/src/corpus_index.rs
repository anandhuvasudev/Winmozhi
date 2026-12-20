//! Build-time offset generation for the existing postcard corpus.
//! Also used by tests to prove compatibility with the corpus packer.
pub fn build_offsets(input: &[u8]) -> Result<(Vec<u8>, Vec<u8>), &'static str> {
    if input.len() > u32::MAX as usize {
        return Err("corpus exceeds 32-bit offset format");
    }
    let (exact, rest) = section_offsets(input, input)?;
    let (skeleton, rest) = section_offsets(input, rest)?;
    if !rest.is_empty() {
        return Err("trailing corpus bytes");
    }
    Ok((exact, skeleton))
}

fn section_offsets<'a>(whole: &'a [u8], section: &'a [u8]) -> Result<(Vec<u8>, &'a [u8]), &'static str> {
    let (count, mut rest) = postcard::take_from_bytes::<usize>(section)
        .map_err(|_| "invalid group count")?;
    if count > rest.len() {
        return Err("invalid corpus group count");
    }
    let mut offsets = Vec::new();
    for _ in 0..count {
        offsets.extend_from_slice(&((whole.len() - rest.len()) as u32).to_le_bytes());
        let (words, tail) = postcard::take_from_bytes::<usize>(rest)
            .map_err(|_| "invalid word count")?;
        rest = tail;
        if words > rest.len() / 2 {
            return Err("invalid corpus word count");
        }
        for _ in 0..words {
            let (_, tail) = postcard::take_from_bytes::<(&str, u32)>(rest)
                .map_err(|_| "invalid corpus word")?;
            rest = tail;
        }
    }
    // End offset for the last group; an empty section still has one sentinel.
    offsets.extend_from_slice(&((whole.len() - rest.len()) as u32).to_le_bytes());
    Ok((offsets, rest))
}
