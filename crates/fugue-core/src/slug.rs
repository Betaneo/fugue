const FALLBACK: &str = "note";

fn fold_accent(c: char) -> Option<char> {
    let folded = match c {
        'á' | 'à' | 'â' | 'ã' | 'ä' | 'å' => 'a',
        'ç' => 'c',
        'é' | 'è' | 'ê' | 'ë' => 'e',
        'í' | 'ì' | 'î' | 'ï' => 'i',
        'ñ' => 'n',
        'ó' | 'ò' | 'ô' | 'õ' | 'ö' | 'ø' => 'o',
        'ú' | 'ù' | 'û' | 'ü' => 'u',
        'ý' | 'ÿ' => 'y',
        'ß' => 's',
        _ => return None,
    };
    Some(folded)
}

pub fn slugify(text: &str) -> String {
    let mut slug = String::new();
    let mut pending_dash = false;
    for c in text.chars().flat_map(char::to_lowercase) {
        // decomposed (nfd) text, as in macos file names, carries accents as combining marks
        if ('\u{300}'..='\u{36f}').contains(&c) {
            continue;
        }
        let c = fold_accent(c).unwrap_or(c);
        if c.is_ascii_alphanumeric() {
            if pending_dash && !slug.is_empty() {
                slug.push('-');
            }
            slug.push(c);
            pending_dash = false;
        } else {
            pending_dash = true;
        }
    }
    if slug.is_empty() {
        FALLBACK.to_owned()
    } else {
        slug
    }
}

pub fn first_line_slug(content: &str) -> String {
    let first = content
        .lines()
        .map(|l| l.trim_start_matches('#').trim())
        .find(|l| !l.is_empty())
        .unwrap_or("");
    slugify(first)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn slugs_are_lowercase_ascii_words_joined_by_dashes() {
        assert_eq!(
            slugify("Fugue Renomeada Pelo Conteúdo!"),
            "fugue-renomeada-pelo-conteudo"
        );
        assert_eq!(
            slugify("  plano: fase 2 / revisão  "),
            "plano-fase-2-revisao"
        );
        assert_eq!(slugify("Ação & Coração"), "acao-coracao");
    }

    #[test]
    fn decomposed_accents_slug_like_composed_ones() {
        assert_eq!(slugify("Revisa\u{303}o final"), "revisao-final");
        assert_eq!(
            slugify("Ac\u{327}a\u{303}o Corac\u{327}a\u{303}o"),
            slugify("Ação Coração")
        );
    }

    #[test]
    fn empty_or_symbolic_text_falls_back() {
        assert_eq!(slugify(""), "note");
        assert_eq!(slugify("!!! ???"), "note");
    }

    #[test]
    fn the_first_non_empty_line_names_the_note() {
        assert_eq!(
            first_line_slug("\n\n# Plano do Sprint\ncorpo"),
            "plano-do-sprint"
        );
        assert_eq!(first_line_slug(""), "note");
    }
}
