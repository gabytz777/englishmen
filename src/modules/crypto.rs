//! Cryptographic helpers using only the standard library. SHA-256 is a small
//! self-contained implementation; random bytes come from the OS where possible.

#[cfg(test)]
use crate::modules::support::call_native;
use crate::runtime::{expect_number, native};
use crate::value::Value;
use std::collections::hash_map::RandomState;
use std::collections::BTreeMap;
use std::hash::{BuildHasher, Hasher};
use std::time::{SystemTime, UNIX_EPOCH};

const MAX_RANDOM_BYTES: usize = 65_536;

const K: [u32; 64] = [
    0x428a2f98, 0x71374491, 0xb5c0fbcf, 0xe9b5dba5, 0x3956c25b, 0x59f111f1, 0x923f82a4, 0xab1c5ed5,
    0xd807aa98, 0x12835b01, 0x243185be, 0x550c7dc3, 0x72be5d74, 0x80deb1fe, 0x9bdc06a7, 0xc19bf174,
    0xe49b69c1, 0xefbe4786, 0x0fc19dc6, 0x240ca1cc, 0x2de92c6f, 0x4a7484aa, 0x5cb0a9dc, 0x76f988da,
    0x983e5152, 0xa831c66d, 0xb00327c8, 0xbf597fc7, 0xc6e00bf3, 0xd5a79147, 0x06ca6351, 0x14292967,
    0x27b70a85, 0x2e1b2138, 0x4d2c6dfc, 0x53380d13, 0x650a7354, 0x766a0abb, 0x81c2c92e, 0x92722c85,
    0xa2bfe8a1, 0xa81a664b, 0xc24b8b70, 0xc76c51a3, 0xd192e819, 0xd6990624, 0xf40e3585, 0x106aa070,
    0x19a4c116, 0x1e376c08, 0x2748774c, 0x34b0bcb5, 0x391c0cb3, 0x4ed8aa4a, 0x5b9cca4f, 0x682e6ff3,
    0x748f82ee, 0x78a5636f, 0x84c87814, 0x8cc70208, 0x90befffa, 0xa4506ceb, 0xbef9a3f7, 0xc67178f2,
];

const INITIAL_STATE: [u32; 8] = [
    0x6a09e667, 0xbb67ae85, 0x3c6ef372, 0xa54ff53a, 0x510e527f, 0x9b05688c, 0x1f83d9ab, 0x5be0cd19,
];

pub fn sha256(input: &[u8]) -> [u8; 32] {
    let mut padded = input.to_vec();
    let bit_length = (input.len() as u64).wrapping_mul(8);
    padded.push(0x80);
    while padded.len() % 64 != 56 {
        padded.push(0);
    }
    padded.extend_from_slice(&bit_length.to_be_bytes());

    let mut state = INITIAL_STATE;
    for block in padded.chunks_exact(64) {
        let mut words = [0u32; 64];
        for (index, word) in words.iter_mut().enumerate().take(16) {
            let bytes: [u8; 4] = block[index * 4..index * 4 + 4]
                .try_into()
                .expect("a SHA-256 block always contains whole words");
            *word = u32::from_be_bytes(bytes);
        }
        for index in 16..64 {
            let left = words[index - 15];
            let right = words[index - 2];
            let s0 = left.rotate_right(7) ^ left.rotate_right(18) ^ (left >> 3);
            let s1 = right.rotate_right(17) ^ right.rotate_right(19) ^ (right >> 10);
            words[index] = words[index - 16]
                .wrapping_add(s0)
                .wrapping_add(words[index - 7])
                .wrapping_add(s1);
        }

        let [mut a, mut b, mut c, mut d, mut e, mut f, mut g, mut h] = state;
        for (index, word) in words.iter().enumerate() {
            let s1 = e.rotate_right(6) ^ e.rotate_right(11) ^ e.rotate_right(25);
            let choose = (e & f) ^ ((!e) & g);
            let t1 = h
                .wrapping_add(s1)
                .wrapping_add(choose)
                .wrapping_add(K[index])
                .wrapping_add(*word);
            let s0 = a.rotate_right(2) ^ a.rotate_right(13) ^ a.rotate_right(22);
            let majority = (a & b) ^ (a & c) ^ (b & c);
            let t2 = s0.wrapping_add(majority);
            h = g;
            g = f;
            f = e;
            e = d.wrapping_add(t1);
            d = c;
            c = b;
            b = a;
            a = t1.wrapping_add(t2);
        }
        state[0] = state[0].wrapping_add(a);
        state[1] = state[1].wrapping_add(b);
        state[2] = state[2].wrapping_add(c);
        state[3] = state[3].wrapping_add(d);
        state[4] = state[4].wrapping_add(e);
        state[5] = state[5].wrapping_add(f);
        state[6] = state[6].wrapping_add(g);
        state[7] = state[7].wrapping_add(h);
    }

    let mut digest = [0u8; 32];
    for (index, word) in state.iter().enumerate() {
        digest[index * 4..index * 4 + 4].copy_from_slice(&word.to_be_bytes());
    }
    digest
}

fn fill_random(bytes: &mut [u8]) {
    #[cfg(unix)]
    {
        if let Ok(mut source) = std::fs::File::open("/dev/urandom") {
            use std::io::Read;
            if source.read_exact(bytes).is_ok() {
                return;
            }
        }
    }
    // `RandomState` is seeded from OS entropy on every platform. Mixing in the
    // clock and process id keeps consecutive fallback draws distinct.
    let mut seed = RandomState::new().build_hasher().finish();
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|time| time.as_nanos() as u64)
        .unwrap_or(0);
    seed ^= nanos.rotate_left(17) ^ ((std::process::id() as u64) << 21);
    for chunk in bytes.chunks_mut(8) {
        seed ^= seed >> 12;
        seed ^= seed << 25;
        seed ^= seed >> 27;
        let word = seed.wrapping_mul(0x2545_f491_4f6c_dd1d);
        for (index, byte) in chunk.iter_mut().enumerate() {
            *byte = (word >> (index * 8)) as u8;
        }
    }
}

fn hex(bytes: &[u8]) -> String {
    let mut out = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        out.push_str(&format!("{byte:02x}"));
    }
    out
}

fn hash_input(value: &Value) -> Result<Vec<u8>, String> {
    match value {
        Value::String(text) => Ok(text.as_bytes().to_vec()),
        Value::Array(items) => items
            .borrow()
            .iter()
            .enumerate()
            .map(|(index, value)| {
                let byte =
                    expect_number(value, &format!("as byte {} for crypto.sha256", index + 1))?;
                if !byte.is_finite() || byte.fract() != 0.0 || byte < 0.0 || byte > 255.0 {
                    return Err(format!(
                        "crypto.sha256 byte {} must be a whole number in 0..=255",
                        index + 1
                    ));
                }
                Ok(byte as u8)
            })
            .collect(),
        other => Err(format!(
            "Type mismatch: expected a string or byte array for crypto.sha256, found {}",
            other.type_name()
        )),
    }
}

pub fn module() -> Value {
    let mut fields = BTreeMap::new();

    fields.insert(
        "sha256".to_string(),
        native("crypto.sha256", |args| {
            let input = hash_input(args.first().unwrap_or(&Value::Null))?;
            Ok(Value::String(hex(&sha256(&input))))
        }),
    );

    fields.insert(
        "randomBytes".to_string(),
        native("crypto.randomBytes", |args| {
            let count = expect_number(
                args.first().unwrap_or(&Value::Null),
                "as the count for crypto.randomBytes",
            )?;
            if !count.is_finite()
                || count.fract() != 0.0
                || count < 0.0
                || count > MAX_RANDOM_BYTES as f64
            {
                return Err(format!(
                    "crypto.randomBytes expects a whole count between 0 and {MAX_RANDOM_BYTES}"
                ));
            }
            let mut bytes = vec![0u8; count as usize];
            fill_random(&mut bytes);
            Ok(Value::new_array(
                bytes
                    .into_iter()
                    .map(|byte| Value::Number(byte as f64))
                    .collect(),
            ))
        }),
    );

    fields.insert(
        "uuid".to_string(),
        native("crypto.uuid", |_args| {
            let mut bytes = [0u8; 16];
            fill_random(&mut bytes);
            bytes[6] = (bytes[6] & 0x0f) | 0x40; // version 4
            bytes[8] = (bytes[8] & 0x3f) | 0x80; // RFC 4122 variant
            let text = hex(&bytes);
            Ok(Value::String(format!(
                "{}-{}-{}-{}-{}",
                &text[0..8],
                &text[8..12],
                &text[12..16],
                &text[16..20],
                &text[20..32]
            )))
        }),
    );

    Value::new_object(fields)
}

#[cfg(test)]
mod tests {
    use super::*;

    fn call(name: &str, args: &[Value]) -> Result<Value, String> {
        call_native(&module(), name, args)
    }

    #[test]
    fn sha256_matches_known_vectors() {
        assert_eq!(
            call("sha256", &[Value::String("abc".to_string())])
                .unwrap()
                .display(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert_eq!(
            call("sha256", &[Value::String(String::new())])
                .unwrap()
                .display(),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        let bytes = Value::new_array(vec![
            Value::Number(97.0),
            Value::Number(98.0),
            Value::Number(99.0),
        ]);
        assert_eq!(
            call("sha256", &[bytes]).unwrap().display(),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );
        assert!(call("sha256", &[]).is_err());
        assert!(call("sha256", &[Value::Number(1.0)]).is_err());
        assert!(call("sha256", &[Value::new_array(vec![Value::Number(256.0)])]).is_err());
    }

    #[test]
    fn random_bytes_are_in_range_and_vary() {
        let first = call("randomBytes", &[Value::Number(32.0)]).unwrap();
        let second = call("randomBytes", &[Value::Number(32.0)]).unwrap();
        let Value::Array(first) = first else {
            panic!("randomBytes should return an array");
        };
        let Value::Array(second) = second else {
            panic!("randomBytes should return an array");
        };
        assert_eq!(first.borrow().len(), 32);
        for value in first.borrow().iter() {
            let Value::Number(n) = value else {
                panic!("bytes must be numbers");
            };
            assert!((0.0..=255.0).contains(n) && n.fract() == 0.0);
        }
        let first_values: Vec<String> = first.borrow().iter().map(Value::display).collect();
        let second_values: Vec<String> = second.borrow().iter().map(Value::display).collect();
        assert_ne!(first_values, second_values);
        assert!(matches!(
            call("randomBytes", &[Value::Number(0.0)]).unwrap(),
            Value::Array(items) if items.borrow().is_empty()
        ));
        for bad in [-1.0, 1.5, f64::NAN, 70_000.0] {
            assert!(call("randomBytes", &[Value::Number(bad)]).is_err());
        }
    }

    #[test]
    fn uuid_has_version_and_variant_bits() {
        let first = call("uuid", &[]).unwrap().display();
        let second = call("uuid", &[]).unwrap().display();
        assert_eq!(first.len(), 36);
        assert_eq!(first.matches('-').count(), 4);
        assert_eq!(first.as_bytes()[14], b'4');
        assert!(matches!(first.as_bytes()[19], b'8' | b'9' | b'a' | b'b'));
        assert_ne!(first, second);
    }
}
