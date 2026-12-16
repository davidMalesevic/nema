//! Namen, die zugleich häufige Wörter sind.
//!
//! «Max Lang: max. 2 Punkte, Text zu lang» – würde Nema hier jedes «lang» und
//! «max» ersetzen, verstünde die KI den Text nicht mehr (C2). Klein
//! geschriebene Fundstellen dieser Namen ersetzt Nema darum nicht
//! automatisch, sondern zeigt sie im Review. Gross geschriebene Fundstellen,
//! Dateinamen und E-Mail-Adressen werden immer ersetzt: Dort ist ein
//! stehengebliebener Name schlimmer als ein veränderter Satz.
//!
//! Die Liste ist bewusst klein. Aufgenommen sind Namen (Vor- oder
//! Nachnamen), die klein geschrieben als gewöhnliches Wort vorkommen:
//! Adjektive und Adverbien («lang», «klein», «ernst»), Abkürzungen («max»),
//! Präpositionen («kraft»), dazu wenige englische Wörter für Texte auf
//! Englisch. Nomen wie «Kraft» oder «Mai» stehen klein geschrieben nur in
//! solchen Wendungen und sind darum mitgezählt.

use crate::spelling::fold;

/// Gefaltet (siehe `spelling::fold`), klein geschrieben.
const COMMON_WORDS: &[&str] = &[
    // Adjektive und Adverbien, die als Nachnamen vorkommen
    "lang", "kurz", "gross", "klein", "jung", "alt", "neu", "frei", "fromm", "gut", "stark", "hart",
    "weiss", "schwarz", "braun", "roth", "wild", "kuehn", "froh", "lieb", "fein", "dick", "sauer",
    "kalt", "warm", "rasch", "schnell", "bald", "still", "fest", "selig", "munter", "ehrlich",
    "lustig", "wacker", "heiter", "frisch", "kraus", "sommer", "winter", "morgen", "kraft",
    // Vornamen, die zugleich Wörter oder Abkürzungen sind
    "max", "ernst", "frank", "rosa", "mai", "maerz", "august", "will", "mark", "may", "grace",
    "hope", "joy", "bill", "art", "rich",
];

/// Ist `name` (ein einzelnes Wort) zugleich ein häufiges Wort?
pub fn is_common_word(name: &str) -> bool {
    let name = name.trim();
    if name.is_empty() || name.contains(char::is_whitespace) || name.contains('@') {
        return false;
    }
    COMMON_WORDS.contains(&fold(name).as_str())
}

/// Ist die Fundstelle klein geschrieben (erster Buchstabe)?
pub fn starts_lowercase(found: &str) -> bool {
    found.chars().find(|c| c.is_alphabetic()).is_some_and(char::is_lowercase)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn common_words() {
        assert!(is_common_word("Lang") && is_common_word("MAX") && is_common_word("März"));
        assert!(!is_common_word("Muster") && !is_common_word("Max Lang") && !is_common_word("max@x.ch"));
        assert!(starts_lowercase("max.") && !starts_lowercase("Max"));
    }
}
