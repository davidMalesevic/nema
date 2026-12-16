//! Codes für Personen und Platzhalter.
//!
//! Ein Code besteht aus einem Präfix und drei Zeichen, z.B. `LE-K7M`:
//!
//! - **Zeichen:** `BCDFGHJKMNPQRTVWXY34679` (23 Zeichen). Ohne Vokale entstehen
//!   kaum Wörter; 0/O, 1/I/L, 2/Z, 5/S und 8 fehlen, weil sie sich verwechseln
//!   lassen.
//! - **Prüfregel:** Sind a, b, c die Positionen der drei Zeichen (ab 0), muss
//!   `a + 2b + 3c` durch 23 teilbar sein. Das ergibt 529 Codes, die sich in
//!   mindestens zwei Zeichen unterscheiden. Ein Zeichendreher ergibt nie einen
//!   anderen gültigen Code, weil die Gewichte paarweise verschieden sind und 23
//!   eine Primzahl ist.
//! - **Vergabe:** zufällig mit `OsRng`, nicht aus Seed, UUID, Name oder
//!   Listenposition abgeleitet. Der Code wird im Projekt gespeichert und bleibt.
//! - `LE` (Lernende) und `MN` (mehrdeutige Namen) teilen sich den Vorrat, damit
//!   auch ein falsches Präfix keinen gültigen Code ergibt. `KL`, `BG` und `PN`
//!   haben je einen eigenen Vorrat.

use rand::seq::SliceRandom;
use std::collections::HashSet;

/// Erlaubte Zeichen in einem Code.
pub const ALPHABET: &str = "BCDFGHJKMNPQRTVWXY34679";
const BASE: usize = 23;

/// Präfixe der Codes.
pub const PERSON: &str = "LE";
pub const AMBIGUOUS: &str = "MN";
pub const CLASS: &str = "KL";
pub const TERM: &str = "BG";
pub const MATRICULATION: &str = "PN";

/// Präfixe, die sich einen Vorrat teilen.
pub fn pool_of(prefix: &str) -> &'static [&'static str] {
    match prefix {
        PERSON | AMBIGUOUS => &[PERSON, AMBIGUOUS],
        CLASS => &[CLASS],
        TERM => &[TERM],
        _ => &[MATRICULATION],
    }
}

fn position(c: char) -> Option<usize> {
    ALPHABET.find(c.to_ascii_uppercase())
}

/// Ist `core` (drei Zeichen, ohne Präfix) ein gültiger Code?
pub fn is_valid_core(core: &str) -> bool {
    let pos: Option<Vec<usize>> = core.chars().map(position).collect();
    match pos.as_deref() {
        Some([a, b, c]) => (a + 2 * b + 3 * c) % BASE == 0,
        _ => false,
    }
}

/// Alle 529 gültigen Codes (ohne Präfix), in fester Reihenfolge.
pub fn all_cores() -> Vec<String> {
    let chars: Vec<char> = ALPHABET.chars().collect();
    let mut out = Vec::with_capacity(BASE * BASE);
    for a in 0..BASE {
        for b in 0..BASE {
            // c so wählen, dass a + 2b + 3c ≡ 0 (mod 23); 3 · 8 ≡ 1
            let c = ((BASE * 3 - (a + 2 * b) % BASE) * 8) % BASE;
            out.push([chars[a], chars[b], chars[c]].iter().collect());
        }
    }
    out
}

/// Die drei Zeichen nach dem Präfix (`LE-K7M-VN` → `K7M`), gross geschrieben.
pub fn core_of(code: &str) -> Option<String> {
    let rest = code.get(3..)?;
    let core: String = rest.chars().take(3).collect();
    (core.chars().count() == 3).then(|| core.to_ascii_uppercase())
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum CodeError {
    /// Alle Codes dieses Vorrats sind vergeben.
    Exhausted(&'static str),
}

impl std::fmt::Display for CodeError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            CodeError::Exhausted(prefix) => write!(
                f,
                "Alle {} Codes für «{prefix}-» sind in diesem Projekt vergeben. Bitte ein neues Projekt anlegen.",
                BASE * BASE
            ),
        }
    }
}

impl std::error::Error for CodeError {}

/// Vergibt zufällig einen freien Code mit Präfix `prefix`. `taken` enthält die
/// bereits vergebenen Codes (ohne Präfix) desselben Vorrats.
pub fn allocate(prefix: &str, taken: &HashSet<String>) -> Result<String, CodeError> {
    let free: Vec<String> = all_cores().into_iter().filter(|c| !taken.contains(c)).collect();
    let exhausted = || CodeError::Exhausted(pool_of(prefix)[0]);
    let core = free.choose(&mut rand::rngs::OsRng).ok_or_else(exhausted)?;
    Ok(format!("{prefix}-{core}"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn checksum_gives_529_codes() {
        let all = all_cores();
        assert_eq!(all.len(), 529);
        assert_eq!(all.iter().collect::<HashSet<_>>().len(), 529);
        assert!(all.iter().all(|c| is_valid_core(c)));
        let chars: Vec<char> = ALPHABET.chars().collect();
        let mut valid = 0;
        for a in &chars {
            for b in &chars {
                for c in &chars {
                    valid += usize::from(is_valid_core(&format!("{a}{b}{c}")));
                }
            }
        }
        assert_eq!(valid, 529, "genau die Codes aus all_cores sind gültig");
    }

    #[test]
    fn no_single_change_or_transposition_is_valid() {
        let chars: Vec<char> = ALPHABET.chars().collect();
        for code in all_cores() {
            let c: Vec<char> = code.chars().collect();
            // ein Zeichen geändert
            for i in 0..3 {
                for &x in &chars {
                    if x != c[i] {
                        let mut d = c.clone();
                        d[i] = x;
                        assert!(!is_valid_core(&d.iter().collect::<String>()), "{code} → {d:?}");
                    }
                }
            }
            // zwei Zeichen vertauscht, auch nicht benachbarte
            for (i, j) in [(0, 1), (1, 2), (0, 2)] {
                if c[i] != c[j] {
                    let mut d = c.clone();
                    d.swap(i, j);
                    assert!(!is_valid_core(&d.iter().collect::<String>()), "{code} → {d:?}");
                }
            }
        }
    }

    #[test]
    fn alphabet_has_no_vowels_or_lookalikes() {
        assert_eq!(ALPHABET.len(), 23);
        for bad in "AEIOUL0125S8Z".chars() {
            assert!(!ALPHABET.contains(bad), "{bad}");
        }
    }

    #[test]
    fn allocation_is_random_unique_and_exhausts() {
        let mut taken = HashSet::new();
        let mut first = Vec::new();
        for i in 0..529 {
            let code = allocate(PERSON, &taken).unwrap();
            assert!(code.starts_with("LE-") && is_valid_core(&code[3..]));
            assert!(taken.insert(core_of(&code).unwrap()), "doppelt: {code}");
            if i < 5 {
                first.push(code);
            }
        }
        assert_eq!(allocate(AMBIGUOUS, &taken), Err(CodeError::Exhausted(PERSON)));
        // zufällig: zwei Durchgänge beginnen (praktisch) nie gleich
        let again: Vec<String> = {
            let mut t = HashSet::new();
            (0..5).map(|_| {
                let c = allocate(PERSON, &t).unwrap();
                t.insert(core_of(&c).unwrap());
                c
            }).collect()
        };
        assert_ne!(first, again);
    }

    #[test]
    fn core_extraction() {
        assert_eq!(core_of("LE-K7M-VN").as_deref(), Some("K7M"));
        assert_eq!(core_of("le-k7m-em@anonym.invalid").as_deref(), Some("K7M"));
        assert_eq!(core_of("LE-"), None);
    }
}
