//! Ein Lernender in einem Projekt.

use serde::{Deserialize, Serialize};
use uuid::Uuid;

#[derive(Debug, Clone, Serialize, Deserialize, PartialEq)]
pub struct Person {
    pub id: Uuid,
    pub first_name: String,
    pub last_name: String,
    #[serde(default)]
    pub emails: Vec<String>,
    #[serde(default)]
    pub matriculation: Option<String>,
    #[serde(default)]
    pub note: String,
}

/// Namenszusätze, die nie einzeln, sondern nur im ganzen Namen ersetzt werden.
pub const NAME_PARTICLES: &[&str] = &[
    "von", "vom", "van", "der", "den", "de", "di", "da", "del", "della", "dos", "das", "do", "du", "des",
    "la", "le", "el", "al", "bin", "ben", "ibn", "ter", "ten", "zu", "zur", "y", "e",
];

/// Einzelne Teile eines mehrteiligen Namens («Beispiel-Muster», «Nina Maria»),
/// ohne Namenszusätze und Teile unter drei Zeichen. Bei einem einteiligen
/// Namen leer.
pub fn name_parts(name: &str) -> Vec<String> {
    let parts: Vec<&str> = name.split(|c: char| c.is_whitespace() || c == '-').filter(|p| !p.is_empty()).collect();
    if parts.len() < 2 {
        return Vec::new();
    }
    parts
        .into_iter()
        .filter(|p| p.chars().count() >= 3 && !NAME_PARTICLES.contains(&p.to_lowercase().as_str()))
        .map(str::to_string)
        .collect()
}

impl Person {
    pub fn new(first_name: impl Into<String>, last_name: impl Into<String>) -> Self {
        Self {
            id: Uuid::new_v4(),
            first_name: first_name.into(),
            last_name: last_name.into(),
            emails: Vec::new(),
            matriculation: None,
            note: String::new(),
        }
    }

    pub fn full_name(&self) -> String {
        format!("{} {}", self.first_name, self.last_name).trim().to_string()
    }

    pub fn last_first(&self) -> String {
        if self.first_name.is_empty() {
            self.last_name.clone()
        } else {
            format!("{}, {}", self.last_name, self.first_name)
        }
    }

    /// Alle Schreibweisen, unter denen diese Person in einem Dokument vorkommen
    /// kann. Der Matcher (M2) baut daraus die Suchmuster.
    pub fn identifiers(&self) -> Vec<String> {
        let mut v = vec![self.full_name(), self.last_first(), self.last_name.clone()];
        if !self.first_name.trim().is_empty() {
            v.push(self.first_name.clone());
        }
        for e in &self.emails {
            v.push(e.clone());
            if let Some(local) = e.split('@').next() {
                if !local.is_empty() {
                    v.push(local.to_string());
                }
            }
        }
        if let Some(m) = &self.matriculation {
            if !m.trim().is_empty() {
                v.push(m.clone());
            }
        }
        v.retain(|s| !s.trim().is_empty());
        v.sort();
        v.dedup();
        v
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parts_of_multi_part_names() {
        assert_eq!(name_parts("Beispiel-Muster"), ["Beispiel", "Muster"]);
        assert_eq!(name_parts("Nina Maria"), ["Nina", "Maria"]);
        assert_eq!(name_parts("von Beispiel"), ["Beispiel"]);
        assert_eq!(name_parts("Li Vu"), Vec::<String>::new());
        assert!(name_parts("Muster").is_empty());
    }

    #[test]
    fn identifiers_cover_variants() {
        let mut p = Person::new("Anna", "Müller");
        p.emails.push("anna.mueller@schule.ch".into());
        p.matriculation = Some("M-2024-017".into());
        let ids = p.identifiers();
        assert!(ids.contains(&"Anna Müller".to_string()));
        assert!(ids.contains(&"Müller, Anna".to_string()));
        assert!(ids.contains(&"Müller".to_string()));
        assert!(ids.contains(&"Anna".to_string()));
        assert!(ids.contains(&"anna.mueller@schule.ch".to_string()));
        assert!(ids.contains(&"anna.mueller".to_string()));
        assert!(ids.contains(&"M-2024-017".to_string()));
    }
}
