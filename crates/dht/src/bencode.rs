// Retain the original bencode slices. Swarm IDs depend on the exact bytes of info.
fn number(bytes: &[u8]) -> Option<usize> {
    if bytes.is_empty()
        || (bytes.len() > 1 && bytes[0] == b'0')
        || !bytes.iter().all(u8::is_ascii_digit)
    {
        return None;
    }
    std::str::from_utf8(bytes).ok()?.parse().ok()
}

pub fn string<'a>(input: &mut &'a [u8]) -> Option<&'a [u8]> {
    let end = input.iter().position(|&b| b == b':')?;
    let len = number(&input[..end])?;
    let (value, rest) = input[end + 1..].split_at_checked(len)?;
    *input = rest;
    Some(value)
}

pub fn item<'a>(input: &mut &'a [u8], depth: usize) -> Option<&'a [u8]> {
    parse_item(input, depth, false)
}

pub(super) fn canonical(value: &[u8]) -> bool {
    let mut rest = value;
    parse_item(&mut rest, 2, true).is_some() && rest.is_empty()
}

fn parse_item<'a>(input: &mut &'a [u8], depth: usize, strict: bool) -> Option<&'a [u8]> {
    if depth > 32 {
        return None;
    }
    let original = *input;
    let (&tag, mut tail) = input.split_first()?;
    match tag {
        b'i' => {
            let end = tail.iter().position(|&b| b == b'e')?;
            let digits = &tail[..end];
            if strict && digits == b"-0" {
                return None;
            }
            number(digits.strip_prefix(b"-").unwrap_or(digits))?;
            *input = &tail[end + 1..];
        }
        b'd' | b'l' => {
            let mut last = None;
            while *tail.first()? != b'e' {
                if tag == b'd' {
                    let key = string(&mut tail)?;
                    if strict && last.replace(key).is_some_and(|prev| prev >= key) {
                        return None;
                    }
                }
                parse_item(&mut tail, depth + 1, strict)?;
            }
            *input = &tail[1..];
        }
        _ => {
            string(input)?;
        }
    }
    Some(&original[..original.len() - input.len()])
}

pub fn entries<'a>(
    dict: &'a [u8],
    mut visit: impl FnMut(&'a [u8], &'a [u8]) -> Option<()>,
) -> Option<()> {
    let mut rest = dict.strip_prefix(b"d")?;
    while rest != b"e" {
        let key = string(&mut rest)?;
        visit(key, item(&mut rest, 1)?)?;
    }
    Some(())
}

pub fn field<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    let mut value = None;
    entries(dict, |name, raw| {
        if key == name && value.replace(raw).is_some() {
            return None;
        }
        Some(())
    })?;
    value
}

pub fn int(dict: &[u8], key: &[u8]) -> Option<usize> {
    number(field(dict, key)?.strip_prefix(b"i")?.strip_suffix(b"e")?)
}

pub fn blob<'a>(dict: &'a [u8], key: &[u8]) -> Option<&'a [u8]> {
    string(&mut field(dict, key)?)
}
