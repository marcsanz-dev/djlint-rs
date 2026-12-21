//! The order in which CPython iterates over a set of literals, which is the
//! order `str()` writes them in.

use super::pyliteral::Literal;

const MIN_TABLE: usize = 8;
const LINEAR_PROBES: usize = 9;
const PERTURB_SHIFT: u32 = 5;
/// The Mersenne prime numbers are hashed by.
const MODULUS: u64 = (1 << 61) - 1;

/// The distinct `items` in the order of a set they are added to one by one.
///
/// Python hashes strings with a key of its own in each run, so a set holding
/// some has no order to follow: it keeps the one it is written in.
pub fn iteration_order(items: &[Literal]) -> Vec<&Literal> {
    let hashes: Option<Vec<u64>> = items.iter().map(hash).collect();
    let Some(hashes) = hashes else {
        return items.iter().collect();
    };
    let mut table: Vec<Option<usize>> = vec![None; MIN_TABLE];
    for used in 1..=items.len() {
        insert(&mut table, &hashes, used - 1);
        if used * 5 >= (table.len() - 1) * 3 {
            let least = if used > 50_000 { used * 2 } else { used * 4 };
            let mut size = MIN_TABLE;
            while size <= least {
                size *= 2;
            }
            let filled = std::mem::replace(&mut table, vec![None; size]);
            for item in filled.into_iter().flatten() {
                insert(&mut table, &hashes, item);
            }
        }
    }
    table.into_iter().flatten().map(|i| &items[i]).collect()
}

/// `set_insert_clean`: put an item in the first free slot of its probe
/// sequence.
fn insert(table: &mut [Option<usize>], hashes: &[u64], item: usize) {
    let mask = table.len() - 1;
    let mut perturb = hashes[item];
    let mut slot = perturb as usize & mask;
    loop {
        let probes = if slot + LINEAR_PROBES <= mask {
            LINEAR_PROBES
        } else {
            0
        };
        if let Some(free) = (slot..=slot + probes).find(|&i| table[i].is_none()) {
            table[free] = Some(item);
            return;
        }
        perturb >>= PERTURB_SHIFT;
        slot = slot
            .wrapping_mul(5)
            .wrapping_add(1)
            .wrapping_add(perturb as usize)
            & mask;
    }
}

/// `hash(value)`, as the unsigned number CPython probes with. `None` where
/// it changes from one run to the next.
fn hash(literal: &Literal) -> Option<u64> {
    match literal {
        Literal::None => Some(0xfca8_6420),
        Literal::Bool(value) => Some(u64::from(*value)),
        Literal::Int(digits) => Some(hash_int(digits)),
        Literal::Float(value) => Some(hash_float(*value)),
        Literal::Complex(real, imaginary) => {
            let hash =
                hash_float(*real).wrapping_add(hash_float(*imaginary).wrapping_mul(1_000_003));
            Some(not_an_error(hash))
        }
        Literal::Tuple(items) => hash_tuple(items),
        _ => None,
    }
}

/// CPython keeps -1 for errors.
fn not_an_error(hash: u64) -> u64 {
    if hash == u64::MAX { hash - 1 } else { hash }
}

fn signed(negative: bool, hash: u64) -> u64 {
    not_an_error(if negative { hash.wrapping_neg() } else { hash })
}

fn hash_int(digits: &str) -> u64 {
    let hash = digits
        .bytes()
        .filter(u8::is_ascii_digit)
        .fold(0, |hash, digit| {
            let value = u128::from(hash) * 10 + u128::from(digit - b'0');
            (value % u128::from(MODULUS)) as u64
        });
    signed(digits.starts_with('-'), hash)
}

/// The number modulo the prime, a power of two being a rotation.
fn hash_float(value: f64) -> u64 {
    if value.is_infinite() {
        return signed(value < 0.0, 314_159);
    }
    let bits = value.to_bits();
    let exponent = (bits >> 52 & 0x7ff) as i32;
    let fraction = bits & ((1 << 52) - 1);
    let (mantissa, exponent) = if exponent == 0 {
        (fraction, -1074)
    } else {
        (fraction | 1 << 52, exponent - 1075)
    };
    let shift = exponent.rem_euclid(61) as u32;
    let hash = (u128::from(mantissa) << shift) % u128::from(MODULUS);
    signed(value < 0.0, hash as u64)
}

fn hash_tuple(items: &[Literal]) -> Option<u64> {
    const PRIME_1: u64 = 11_400_714_785_074_694_791;
    const PRIME_2: u64 = 14_029_467_366_897_019_727;
    const PRIME_5: u64 = 2_870_177_450_012_600_261;
    let mut hashed = PRIME_5;
    for item in items {
        hashed = hashed
            .wrapping_add(hash(item)?.wrapping_mul(PRIME_2))
            .rotate_left(31)
            .wrapping_mul(PRIME_1);
    }
    hashed = hashed.wrapping_add(items.len() as u64 ^ (PRIME_5 ^ 3_527_539));
    Some(if hashed == u64::MAX {
        1_546_275_796
    } else {
        hashed
    })
}

#[cfg(test)]
mod tests {
    use crate::format::pyliteral::literal_eval;

    #[track_caller]
    fn same(source: &str, expected: &str) {
        assert_eq!(literal_eval(source).unwrap().repr(), expected, "{source}");
    }

    #[test]
    fn orders_as_cpython() {
        same("{1, None, 2.5}", "{None, 1, 2.5}");
        same("{3, 1, 2}", "{1, 2, 3}");
        same("{-1, -2, 100, 7, 15}", "{100, 7, 15, -2, -1}");
        same(
            "{(1, 2), (3, 4), 1j, 1e300}",
            "{1j, (1, 2), 1e+300, (3, 4)}",
        );
    }

    #[test]
    fn keeps_strings_in_place() {
        same("{'b', 'a', 1}", "{'b', 'a', 1}");
    }
}
