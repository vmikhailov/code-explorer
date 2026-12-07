//! Database table `DataSensitivity` dictionary classifier (mirrors C# `DataSensitivityEnricher.cs`).

use ce_ontology::DataSensitivity;

const SECRET_WORDS: &[&str] = &[
    "secret",
    "password",
    "passwd",
    "credential",
    "apikey",
    "privatekey",
    "signingkey",
    "refreshtoken",
    "accesstoken",
    "sessiontoken",
    "oauthtoken",
    "usertoken",
    "authtoken",
    "resettoken",
    "verificationtoken",
    "infratoken",
    "apitoken",
    "clientsecret",
    "mfasecret",
    "totpsecret",
    "twofactor",
];

const PCI_WORDS: &[&str] = &[
    "creditcard",
    "paymentcard",
    "cardnumber",
    "cardvault",
    "billingcard",
    "cvv",
    "cvc",
    "iban",
    "bankaccount",
    "routingnumber",
    "panhash",
    "cardtoken",
    "stripecustomer",
    "paymentmethod",
];

const TABLE_PII_WORDS: &[&str] = &[
    "customer",
    "user",
    "buyer",
    "employee",
    "patient",
    "person",
    "profile",
    "accountholder",
    "contact",
    "invite",
    "owner",
];

const COLUMN_PII_WORDS: &[&str] = &[
    "passport",
    "ssn",
    "socialsecurity",
    "taxid",
    "nationalid",
    "driverlicense",
    "email",
    "phone",
    "mobile",
    "homeaddress",
    "streetaddress",
    "birthdate",
    "dateofbirth",
    "firstname",
    "lastname",
    "fullname",
    "ipaddress",
];

/// Classifies a database table's [`DataSensitivity`] from its table name, optional ORM entity name,
/// and column names, matching C# `DataSensitivityEnricher.ClassifyTable` 1-to-1.
pub fn classify_table_sensitivity(
    table_name: &str,
    entity_name: Option<&str>,
    column_names: &[&str],
) -> DataSensitivity {
    let mut highest = DataSensitivity::Unspecified;

    for candidate in [Some(table_name), entity_name].into_iter().flatten() {
        let trimmed = candidate.trim();
        if trimmed.is_empty() {
            continue;
        }
        let terms = split_identifier_terms(trimmed);
        if matches_any(&terms, SECRET_WORDS) {
            return DataSensitivity::Secret;
        }
        if matches_any(&terms, PCI_WORDS) {
            highest = DataSensitivity::Pci;
        } else if highest == DataSensitivity::Unspecified
            && (matches_any(&terms, TABLE_PII_WORDS) || matches_any(&terms, COLUMN_PII_WORDS))
        {
            highest = DataSensitivity::Pii;
        }
    }

    for &col in column_names {
        let trimmed = col.trim();
        if trimmed.is_empty() || is_foreign_key_or_id_column(trimmed) {
            continue;
        }
        let terms = split_identifier_terms(trimmed);
        if matches_any(&terms, SECRET_WORDS) {
            return DataSensitivity::Secret;
        }
        if matches_any(&terms, PCI_WORDS) {
            highest = DataSensitivity::Pci;
        } else if highest == DataSensitivity::Unspecified && matches_any(&terms, COLUMN_PII_WORDS) {
            highest = DataSensitivity::Pii;
        }
    }

    highest
}

fn split_identifier_terms(raw: &str) -> Vec<String> {
    let chars: Vec<char> = raw.chars().collect();
    let mut raw_words: Vec<String> = Vec::with_capacity(6);
    let mut start: Option<usize> = None;

    for i in 0..chars.len() {
        let ch = chars[i];
        if !ch.is_ascii_alphanumeric() {
            if let Some(s) = start.take() {
                let word: String = chars[s..i].iter().map(char::to_ascii_lowercase).collect();
                raw_words.push(singularize(&word));
            }
            continue;
        }

        match start {
            None => start = Some(i),
            Some(s) => {
                let prev = chars[i - 1];
                let next_is_lower = chars.get(i + 1).is_some_and(|c| c.is_ascii_lowercase());
                if ch.is_ascii_uppercase()
                    && (prev.is_ascii_lowercase() || (prev.is_ascii_uppercase() && next_is_lower))
                {
                    let word: String = chars[s..i].iter().map(char::to_ascii_lowercase).collect();
                    raw_words.push(singularize(&word));
                    start = Some(i);
                }
            }
        }
    }

    if let Some(s) = start {
        let word: String = chars[s..].iter().map(char::to_ascii_lowercase).collect();
        raw_words.push(singularize(&word));
    }

    let mut terms = Vec::with_capacity(raw_words.len() * 2);
    for i in 0..raw_words.len() {
        terms.push(raw_words[i].clone());
        if i + 1 < raw_words.len() {
            let mut compound = String::with_capacity(raw_words[i].len() + raw_words[i + 1].len());
            compound.push_str(&raw_words[i]);
            compound.push_str(&raw_words[i + 1]);
            terms.push(compound);
        }
    }
    terms
}

fn singularize(word: &str) -> String {
    if word.len() <= 3 {
        return word.to_owned();
    }
    if let Some(stem) = word.strip_suffix("ies")
        && word.len() > 4
    {
        return format!("{stem}y");
    }
    if word.ends_with('s') && !word.ends_with("ss") && !word.ends_with("us") {
        return word[..word.len() - 1].to_owned();
    }
    word.to_owned()
}

fn is_foreign_key_or_id_column(col: &str) -> bool {
    let lower = col.to_ascii_lowercase();
    if lower.ends_with("_id") || lower.ends_with("_uuid") {
        return true;
    }
    let bytes = col.as_bytes();
    if bytes.len() > 2 && col.ends_with("Id") && bytes[bytes.len() - 3].is_ascii_lowercase() {
        return true;
    }
    bytes.len() > 4 && col.ends_with("Uuid") && bytes[bytes.len() - 5].is_ascii_lowercase()
}

#[inline]
fn matches_any(terms: &[String], dict: &[&str]) -> bool {
    terms.iter().any(|t| dict.contains(&t.as_str()))
}
