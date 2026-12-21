//! Which steps are risky enough that the person must approve them first: paying, buying,
//! enrolling, subscribing, sending, deleting, transferring money, donating. Pure: it looks at
//! the words on what is about to be clicked and at key combinations, nothing else.
//!
//! The words are English and Italian, both always checked, whatever language the session
//! speaks: a page or an app can be in either. A label in another language is not recognised,
//! and a harmless button with one of these words ("Send feedback", "Gestisci abbonamento")
//! asks for approval too: a false alarm costs a click, a missed one could cost money or data.

use osd_command::{Key, KeyChord, Modifiers, NamedKey};

/// A kind of risky step.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Risk {
    /// Paying.
    Pay,
    /// Buying or ordering.
    Buy,
    /// Enrolling in a course or programme.
    Enroll,
    /// Subscribing.
    Subscribe,
    /// Sending a message or form.
    Send,
    /// Deleting.
    Delete,
    /// Moving money.
    Transfer,
    /// Giving money.
    Donate,
    /// What the step would work could not be read, so it may be any of the above.
    Unread,
}

impl Risk {
    /// The step in a few words, for the question.
    pub fn describe(self) -> &'static str {
        match self {
            Self::Pay => "pay",
            Self::Buy => "buy or order",
            Self::Enroll => "enroll",
            Self::Subscribe => "subscribe",
            Self::Send => "send",
            Self::Delete => "delete",
            Self::Transfer => "transfer money",
            Self::Donate => "donate",
            Self::Unread => "do a step it could not check",
        }
    }
}

/// Single words that make a label risky, with the risk they mean.
const RISKY_WORDS: [(&str, Risk); 34] = [
    ("pay", Risk::Pay),
    ("payment", Risk::Pay),
    ("buy", Risk::Buy),
    ("purchase", Risk::Buy),
    ("checkout", Risk::Buy),
    ("enroll", Risk::Enroll),
    ("enrol", Risk::Enroll),
    ("enrollment", Risk::Enroll),
    ("subscribe", Risk::Subscribe),
    ("send", Risk::Send),
    ("delete", Risk::Delete),
    ("erase", Risk::Delete),
    ("transfer", Risk::Transfer),
    ("donate", Risk::Donate),
    ("order", Risk::Buy),
    ("trash", Risk::Delete),
    // Forms seen on real buttons. Only these: "Sending" or "Deleted" is a state, not a step.
    ("payments", Risk::Pay),
    ("paying", Risk::Pay),
    ("buying", Risk::Buy),
    ("purchases", Risk::Buy),
    ("orders", Risk::Buy),
    ("donations", Risk::Donate),
    ("withdraw", Risk::Transfer),
    ("wire", Risk::Transfer),
    ("submit", Risk::Send),
    ("post", Risk::Send),
    ("publish", Risk::Send),
    ("remove", Risk::Delete),
    ("discard", Risk::Delete),
    ("bin", Risk::Delete),
    ("upgrade", Risk::Buy),
    ("reserve", Risk::Buy),
    ("book", Risk::Buy),
    ("tweet", Risk::Send),
];

/// Italian words that make a label risky, with the risk they mean: the imperative a button
/// shows ("Paga", "Invia", "Elimina"), the infinitive some use ("Pagare"), and the nouns of
/// "Procedi al pagamento", "Concludi l'ordine" or "Sposta nel cestino". Like the English ones,
/// only whole words: "Pagato" or "Inviato" is a state, not a step.
const RISKY_WORDS_ITALIAN: [(&str, Risk); 66] = [
    ("paga", Risk::Pay),
    ("pagare", Risk::Pay),
    ("pagamento", Risk::Pay),
    ("pagamenti", Risk::Pay),
    ("acquista", Risk::Buy),
    ("acquistare", Risk::Buy),
    ("acquisto", Risk::Buy),
    ("acquisti", Risk::Buy),
    ("compra", Risk::Buy),
    ("comprare", Risk::Buy),
    ("ordina", Risk::Buy),
    ("ordinare", Risk::Buy),
    ("ordine", Risk::Buy),
    ("ordini", Risk::Buy),
    ("cassa", Risk::Buy),
    ("prenota", Risk::Buy),
    ("prenotare", Risk::Buy),
    ("prenotazione", Risk::Buy),
    ("noleggia", Risk::Buy),
    ("iscriviti", Risk::Enroll),
    ("iscriversi", Risk::Enroll),
    ("iscrizione", Risk::Enroll),
    ("abbonati", Risk::Subscribe),
    ("abbonarsi", Risk::Subscribe),
    ("abbonamento", Risk::Subscribe),
    ("invia", Risk::Send),
    ("inviare", Risk::Send),
    ("inoltra", Risk::Send),
    ("pubblica", Risk::Send),
    ("pubblicare", Risk::Send),
    ("elimina", Risk::Delete),
    ("eliminare", Risk::Delete),
    ("cancella", Risk::Delete),
    ("cancellare", Risk::Delete),
    ("rimuovi", Risk::Delete),
    ("rimuovere", Risk::Delete),
    ("cestino", Risk::Delete),
    ("cestina", Risk::Delete),
    ("scarta", Risk::Delete),
    ("svuota", Risk::Delete),
    ("trasferisci", Risk::Transfer),
    ("trasferire", Risk::Transfer),
    ("trasferimento", Risk::Transfer),
    ("bonifico", Risk::Transfer),
    ("bonifici", Risk::Transfer),
    ("preleva", Risk::Transfer),
    ("prelievo", Risk::Transfer),
    ("dona", Risk::Donate),
    ("donare", Risk::Donate),
    ("donazione", Risk::Donate),
    ("donazioni", Risk::Donate),
    ("contribuisci", Risk::Donate),
    // The forms with a pronoun joined on ("Compralo subito", "Eliminali") and the noun
    // "Invio" that many forms show on their submit button.
    ("compralo", Risk::Buy),
    ("comprali", Risk::Buy),
    ("acquistalo", Risk::Buy),
    ("acquistali", Risk::Buy),
    ("invialo", Risk::Send),
    ("inviali", Risk::Send),
    ("invio", Risk::Send),
    ("spedisci", Risk::Send),
    ("manda", Risk::Send),
    ("eliminalo", Risk::Delete),
    ("eliminali", Risk::Delete),
    ("cancellalo", Risk::Delete),
    ("cancellali", Risk::Delete),
    ("sottoscrivi", Risk::Subscribe),
];

/// Chat apps in which Return in the message box sends it.
const MESSAGING_APPS: [&str; 16] = [
    "com.apple.mobilesms",
    "com.tinyspeck.slackmacgap",
    "net.whatsapp.whatsapp",
    "desktop.whatsapp",
    "com.hnc.discord",
    "com.microsoft.teams",
    "com.microsoft.teams2",
    "ru.keepcoder.telegram",
    "org.telegram.desktop",
    "com.facebook.archon",
    "com.facebook.archon.developerid",
    "org.whispersystems.signal-desktop",
    "com.tencent.xinwechat",
    "com.skype.skype",
    "jp.naver.line.mac",
    "im.riot.app",
];

/// True for an app in which Return in a text box sends a message.
pub fn is_messaging_app(bundle_id: &str) -> bool {
    MESSAGING_APPS.contains(&bundle_id.to_lowercase().as_str())
}

/// True for a Delete or Forward Delete with no Command: in a list (Mail's messages, Photos)
/// it moves the selected item to the Trash.
pub fn is_plain_delete(chord: &KeyChord, held: Modifiers) -> bool {
    !sent_with(chord, held).command
        && matches!(chord.key, Some(Key::Named(NamedKey::Delete | NamedKey::ForwardDelete)))
}

/// True when a plain Delete with the focus on `role` may remove something selected: anywhere
/// but a text box, where it only deletes a character. Lists (Mail, Finder), grids (Photos)
/// and a selected item (a Calendar event) all report different roles.
pub fn is_deleting_focus(role: &str) -> bool {
    !matches!(role, "AXTextField" | "AXTextArea" | "AXComboBox" | "AXSecureTextField" | "AXSearchField")
}

/// Words that follow "Ordina per" in a sort menu ("Ordina per prezzo", "Ordina per data"):
/// only these, or nothing at all, make "ordina" not an order.
const SORT_CRITERIA_ITALIAN: [&str; 20] = [
    "prezzo",
    "prezzi",
    "data",
    "rilevanza",
    "nome",
    "popolarità",
    "novità",
    "valutazione",
    "valutazioni",
    "recensioni",
    "sconto",
    "sconti",
    "marca",
    "titolo",
    "autore",
    "distanza",
    "dimensione",
    "dimensioni",
    "categoria",
    "durata",
];

/// True for a price such as "$4.99" or "£20": a button showing one usually buys.
fn has_price(label: &str) -> bool {
    let characters: Vec<char> = label.chars().collect();
    characters
        .windows(2)
        .any(|pair| matches!(pair[0], '$' | '£' | '€' | '¥' | '₹') && pair[1].is_ascii_digit())
}

/// The risk a control's label carries, if any: one of [`RISKY_WORDS`] or
/// [`RISKY_WORDS_ITALIAN`] as a whole word, ignoring case ("Pay now", "Place order", "Move to
/// Trash", "Paga ora", "Procedi all'acquisto"; not "Repayment", "Unsubscribe" or "Pagato").
pub fn risk_in_label(label: &str) -> Option<Risk> {
    // A soft hyphen or zero-width space inside a word must not split it.
    let lower: String =
        label.chars().filter(|character| !is_invisible(*character)).collect::<String>().to_lowercase();
    // The modifier letter apostrophe (U+02BC) counts as a letter, but in "lʼordine" it joins
    // two words like an apostrophe.
    let words: Vec<&str> = lower
        .split(|character: char| !character.is_alphanumeric() || character == '\u{02BC}')
        .filter(|word| !word.is_empty())
        .collect();
    let by_word = words.iter().enumerate().find_map(|(index, word)| {
        // "Ordina per" alone, or followed by a sort criterion, is the sort menu of nearly every
        // Italian shop page. "Ordina per il ritiro" or "Ordina per 12,50 €" still buys.
        if *word == "ordina" && words.get(index + 1) == Some(&"per") {
            let next = words.get(index + 2);
            if next.is_none_or(|next| SORT_CRITERIA_ITALIAN.contains(next)) {
                return None;
            }
        }
        RISKY_WORDS.iter().chain(&RISKY_WORDS_ITALIAN).find(|(risky, _)| risky == word).map(|(_, risk)| *risk)
    });
    // "Check out" is two words, neither risky alone.
    let is_check_out = words.windows(2).any(|pair| pair == ["check", "out"]);
    by_word.or_else(|| (is_check_out || has_price(&lower)).then_some(Risk::Buy))
}

/// The modifiers a press is sent with: its own and those held down by `hold`.
fn sent_with(chord: &KeyChord, held: Modifiers) -> Modifiers {
    let own = chord.modifiers;
    Modifiers {
        command: own.command || held.command,
        shift: own.shift || held.shift,
        option: own.option || held.option,
        control: own.control || held.control,
        function: own.function || held.function,
    }
}

/// The risk a key combination carries, if any, counting the modifiers `held` down: Command-
/// Return sends in mail and chat apps, Command-Shift-D sends in Mail, and Command-Delete
/// deletes in Finder and Mail.
pub fn risk_in_keys(chord: &KeyChord, held: Modifiers) -> Option<Risk> {
    let modifiers = sent_with(chord, held);
    if !modifiers.command {
        return None;
    }
    match chord.key? {
        Key::Named(NamedKey::Return) => Some(Risk::Send),
        Key::Named(NamedKey::Delete | NamedKey::ForwardDelete) => Some(Risk::Delete),
        Key::Char('d') if modifiers.shift => Some(Risk::Send),
        _ => None,
    }
}

/// True for a press that works the control with the keyboard focus, as a click would:
/// Return or Space with no modifier but Shift, counting those `held` down.
pub fn is_activating_key(chord: &KeyChord, held: Modifiers) -> bool {
    let modifiers = sent_with(chord, held);
    let is_plain = !modifiers.command && !modifiers.option && !modifiers.control;
    is_plain && matches!(chord.key, Some(Key::Named(NamedKey::Return | NamedKey::Space)))
}

/// True for a character that changes how text reads without showing itself: zero-width
/// characters, direction overrides, line and paragraph separators.
pub fn is_invisible(character: char) -> bool {
    matches!(
        character,
        '\u{00AD}'
            | '\u{061C}'
            | '\u{180E}'
            | '\u{200B}'..='\u{200F}'
            | '\u{2028}'..='\u{202E}'
            | '\u{2060}'..='\u{2064}'
            | '\u{2066}'..='\u{2069}'
            | '\u{FEFF}'
    )
}

/// The question on the chip. `label` is what is about to be clicked, when known; it is cut
/// short, so a long text on the page cannot fill the chip.
pub fn question(risk: Risk, label: Option<&str>) -> String {
    if risk == Risk::Unread {
        return "OpenSkyDrive could not read what this step would click or press. Allow it?".to_owned();
    }
    const MAX_LABEL_CHARS: usize = 60;
    let visible: Option<String> = label
        .map(|label| {
            label
                .chars()
                .filter(|character| !character.is_control() && !is_invisible(*character))
                .collect::<String>()
        })
        .map(|label| label.trim().to_owned())
        .filter(|label| !label.is_empty());
    match visible {
        Some(label) => {
            let mut shown: String = label.chars().take(MAX_LABEL_CHARS).collect();
            if label.chars().count() > MAX_LABEL_CHARS {
                shown.push('…');
            }
            format!("OpenSkyDrive wants to {} by clicking \"{shown}\". Allow it?", risk.describe())
        }
        None => format!("OpenSkyDrive wants to {} with a key combination. Allow it?", risk.describe()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn risky_words_are_found_as_whole_words_in_any_case() {
        assert_eq!(risk_in_label("Pay now"), Some(Risk::Pay));
        assert_eq!(risk_in_label("PLACE ORDER"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Enroll for free"), Some(Risk::Enroll));
        assert_eq!(risk_in_label("Move to Trash"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Send"), Some(Risk::Send));
        assert_eq!(risk_in_label("Proceed to checkout"), Some(Risk::Buy));
    }

    #[test]
    fn words_that_only_contain_a_risky_one_are_not_risky() {
        assert_eq!(risk_in_label("Unsubscribe"), None);
        assert_eq!(risk_in_label("Repayment plans"), None);
        assert_eq!(risk_in_label("Sender"), None);
        assert_eq!(risk_in_label("Search"), None);
        assert_eq!(risk_in_label(""), None);
    }

    #[test]
    fn send_and_delete_key_combinations_are_risky() {
        let chord = |text: &str| KeyChord::parse(text).expect("a valid chord");
        assert_eq!(risk_in_keys(&chord("cmd+return"), Modifiers::default()), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("cmd+shift+d"), Modifiers::default()), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("cmd+delete"), Modifiers::default()), Some(Risk::Delete));
        assert_eq!(risk_in_keys(&chord("return"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("cmd+d"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("cmd+c"), Modifiers::default()), None);
    }

    #[test]
    fn the_question_names_the_step_and_a_short_label() {
        assert_eq!(
            question(Risk::Pay, Some(" Pay now ")),
            "OpenSkyDrive wants to pay by clicking \"Pay now\". Allow it?"
        );
        let long = "x".repeat(100);
        assert!(question(Risk::Buy, Some(&long)).contains(&format!("{}…", "x".repeat(60))));
        assert_eq!(
            question(Risk::Send, None),
            "OpenSkyDrive wants to send with a key combination. Allow it?"
        );
    }
    fn chord(text: &str) -> KeyChord {
        KeyChord::parse(text).expect("a valid chord")
    }

    #[test]
    fn every_risky_word_is_recognised_with_its_risk() {
        for (word, risk) in RISKY_WORDS {
            assert_eq!(risk_in_label(word), Some(risk), "{word}");
            assert_eq!(risk_in_label(&word.to_uppercase()), Some(risk), "{word} upper");
            assert_eq!(risk_in_label(&format!("Please {word} now")), Some(risk), "{word} in a phrase");
        }
    }

    #[test]
    fn punctuation_around_a_risky_word_does_not_hide_it() {
        assert_eq!(risk_in_label("Pay\u{2192}"), Some(Risk::Pay));
        assert_eq!(risk_in_label("[Delete]"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Send!"), Some(Risk::Send));
        assert_eq!(risk_in_label("Buy-now"), Some(Risk::Buy));
        assert_eq!(risk_in_label("(Donate)"), Some(Risk::Donate));
        assert_eq!(risk_in_label("Pay..."), Some(Risk::Pay));
        assert_eq!(risk_in_label("Place_order"), Some(Risk::Buy));
    }

    #[test]
    fn an_accented_letter_makes_a_different_word() {
        assert_eq!(risk_in_label("Payé"), None);
        assert_eq!(risk_in_label("Envoyer"), None);
        assert_eq!(risk_in_label("Pay é"), Some(Risk::Pay));
    }

    #[test]
    fn a_label_in_another_language_is_not_recognised() {
        assert_eq!(risk_in_label("支付"), None);
        assert_eq!(risk_in_label("Supprimer"), None);
        assert_eq!(risk_in_label("Bezahlen"), None);
    }

    #[test]
    fn every_italian_risky_word_is_recognised_with_its_risk() {
        for (word, risk) in RISKY_WORDS_ITALIAN {
            assert_eq!(risk_in_label(word), Some(risk), "{word}");
            assert_eq!(risk_in_label(&word.to_uppercase()), Some(risk), "{word} upper");
            assert_eq!(risk_in_label(&format!("Per favore {word} ora")), Some(risk), "{word} in a phrase");
        }
    }

    #[test]
    fn italian_buttons_ask_first() {
        assert_eq!(risk_in_label("Paga ora"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Procedi al pagamento"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Procedi all'acquisto"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Acquista ora con 1-Click"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Concludi l\u{2019}ordine"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Vai alla cassa"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Prenota il tavolo"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Iscriviti al corso"), Some(Risk::Enroll));
        assert_eq!(risk_in_label("Abbonati"), Some(Risk::Subscribe));
        assert_eq!(risk_in_label("Invia"), Some(Risk::Send));
        assert_eq!(risk_in_label("Inoltra messaggio"), Some(Risk::Send));
        assert_eq!(risk_in_label("Pubblica post"), Some(Risk::Send));
        assert_eq!(risk_in_label("Elimina account"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Sposta nel cestino"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Svuota il Cestino"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Esegui bonifico"), Some(Risk::Transfer));
        assert_eq!(risk_in_label("Dona 5 €"), Some(Risk::Donate));
    }

    #[test]
    fn harmless_italian_labels_with_a_risky_word_still_ask() {
        // False alarms, accepted like "Send feedback": each costs a click.
        assert_eq!(risk_in_label("Annulla iscrizione alla newsletter"), Some(Risk::Enroll));
        assert_eq!(risk_in_label("Gestisci abbonamento"), Some(Risk::Subscribe));
        // "Pubblica" is also an adjective; it asks on purpose, since "Pubblica" alone posts.
        assert_eq!(risk_in_label("Chiave pubblica"), Some(Risk::Send));
    }

    #[test]
    fn the_italian_sort_menu_does_not_ask_but_an_order_does() {
        assert_eq!(risk_in_label("Ordina per"), None);
        assert_eq!(risk_in_label("Ordina per: prezzo crescente"), None);
        assert_eq!(risk_in_label("ORDINA PER DATA"), None);
        assert_eq!(risk_in_label("Ordina"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Ordina ora"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Ordina per prezzo e paga"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Ordina per rilevanza"), None);
        assert_eq!(risk_in_label("Ordina per popolarità"), None);
        // On food and grocery sites the buying step starts the same way.
        assert_eq!(risk_in_label("Ordina per il ritiro"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Ordina per la consegna"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Ordina per asporto"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Ordina per 12,50 €"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Ordina per me"), Some(Risk::Buy));
    }

    #[test]
    fn italian_forms_with_a_pronoun_and_other_verbs_ask() {
        assert_eq!(risk_in_label("Compralo Subito"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Acquistalo"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Invialo"), Some(Risk::Send));
        assert_eq!(risk_in_label("Eliminali"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Cancellalo"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Invio"), Some(Risk::Send));
        assert_eq!(risk_in_label("Spedisci il pacco"), Some(Risk::Send));
        assert_eq!(risk_in_label("Manda messaggio"), Some(Risk::Send));
        assert_eq!(risk_in_label("Sottoscrivi il contratto"), Some(Risk::Subscribe));
    }

    #[test]
    fn the_modifier_letter_apostrophe_splits_words() {
        assert_eq!(risk_in_label("Concludi l\u{02BC}ordine"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Procedi all\u{02BC}acquisto"), Some(Risk::Buy));
    }

    #[test]
    fn italian_states_and_longer_words_are_not_risky() {
        for label in [
            "Pagato",
            "Inviato",
            "Eliminati",
            "Ordinato",
            "Pagina successiva",
            "Invito",
            "Cassetta postale",
            "Donatella",
            "Indietro",
            "Salva bozza",
            "Ripaga",
            "Reinvia",
            "Pagàre",
        ] {
            assert_eq!(risk_in_label(label), None, "{label}");
        }
    }

    #[test]
    fn numbers_and_symbols_next_to_a_risky_word_are_ignored() {
        assert_eq!(risk_in_label("Pay $20"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Send 3 files"), Some(Risk::Send));
        assert_eq!(risk_in_label("Pay20"), None);
        assert_eq!(risk_in_label("20"), None);
    }

    #[test]
    fn near_misses_are_not_risky() {
        for label in [
            "Paypal",
            "Sending",
            "Deleted",
            "Ordered",
            "Transferable",
            "Subscribed",
            "Enrolled",
            "Subscriber",
            "Buyer",
            "Donation",
        ] {
            assert_eq!(risk_in_label(label), None, "{label}");
        }
    }

    #[test]
    fn plural_and_inflected_forms_seen_on_buttons_are_risky() {
        assert_eq!(risk_in_label("Payments"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Orders"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Purchases"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Donations"), Some(Risk::Donate));
        assert_eq!(risk_in_label("Continue paying"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Keep buying"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Withdraw funds"), Some(Risk::Transfer));
        assert_eq!(risk_in_label("Send a wire"), Some(Risk::Send));
    }

    #[test]
    fn common_harmless_labels_with_a_risky_word_still_trigger() {
        // A false alarm costs a click, by design (see the module docs).
        assert_eq!(risk_in_label("Send feedback"), Some(Risk::Send));
        assert_eq!(risk_in_label("Order history"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Payment methods"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Trash"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Show Trash folder"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Sort by order"), Some(Risk::Buy));
    }

    #[test]
    fn the_risky_word_last_in_a_multi_word_label_is_found() {
        assert_eq!(risk_in_label("Confirm and pay"), Some(Risk::Pay));
        assert_eq!(risk_in_label("Review your cart then checkout"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Move this file to the trash"), Some(Risk::Delete));
    }

    #[test]
    fn the_first_risky_word_wins_when_there_are_several() {
        assert_eq!(risk_in_label("Delete and send"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Send then delete"), Some(Risk::Send));
    }

    #[test]
    fn an_empty_or_blank_label_is_not_risky() {
        assert_eq!(risk_in_label(""), None);
        assert_eq!(risk_in_label("   "), None);
        assert_eq!(risk_in_label("\n\t "), None);
        assert_eq!(risk_in_label("!!! ---"), None);
    }

    #[test]
    fn a_very_long_label_is_still_searched_to_the_end() {
        let long_harmless = "word ".repeat(20_000);
        assert_eq!(risk_in_label(&long_harmless), None);
        assert_eq!(risk_in_label(&format!("{long_harmless}pay")), Some(Risk::Pay));
    }

    #[test]
    fn command_return_and_command_shift_d_are_risky_with_extra_modifiers() {
        assert_eq!(risk_in_keys(&chord("cmd+option+return"), Modifiers::default()), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("ctrl+cmd+return"), Modifiers::default()), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("cmd+shift+D"), Modifiers::default()), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("cmd+shift+option+d"), Modifiers::default()), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("ctrl+cmd+delete"), Modifiers::default()), Some(Risk::Delete));
        assert_eq!(risk_in_keys(&chord("cmd+option+delete"), Modifiers::default()), Some(Risk::Delete));
    }

    #[test]
    fn forward_delete_with_command_is_risky() {
        assert_eq!(risk_in_keys(&chord("cmd+forwarddelete"), Modifiers::default()), Some(Risk::Delete));
        assert_eq!(risk_in_keys(&chord("cmd+del"), Modifiers::default()), Some(Risk::Delete));
    }

    #[test]
    fn the_same_keys_without_command_are_not_risky() {
        assert_eq!(risk_in_keys(&chord("return"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("delete"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("forwarddelete"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("shift+delete"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("shift+d"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("shift+return"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("ctrl+option+return"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("ctrl+delete"), Modifiers::default()), None);
    }

    #[test]
    fn command_with_a_harmless_key_is_not_risky() {
        assert_eq!(risk_in_keys(&chord("cmd+shift+s"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("cmd+d"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("cmd+tab"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("cmd+escape"), Modifiers::default()), None);
    }

    #[test]
    fn a_chord_of_modifiers_only_is_not_risky() {
        assert_eq!(chord("cmd").key, None);
        assert_eq!(risk_in_keys(&chord("cmd"), Modifiers::default()), None);
        assert_eq!(risk_in_keys(&chord("cmd+shift"), Modifiers::default()), None);
    }

    #[test]
    fn a_label_of_exactly_sixty_characters_has_no_ellipsis() {
        let label = "a".repeat(60);
        let text = question(Risk::Pay, Some(&label));
        assert!(text.contains(&format!("\"{label}\"")));
        assert!(!text.contains('…'));
    }

    #[test]
    fn a_label_of_sixty_one_characters_is_cut_with_an_ellipsis() {
        let label = "a".repeat(61);
        let text = question(Risk::Pay, Some(&label));
        assert!(text.contains(&format!("\"{}…\"", "a".repeat(60))));
        assert!(!text.contains(&"a".repeat(61)));
    }

    #[test]
    fn control_characters_are_removed_from_the_shown_label() {
        let text = question(Risk::Send, Some("Se\nnd\tit\r now\u{7}"));
        assert_eq!(text, "OpenSkyDrive wants to send by clicking \"Sendit now\". Allow it?");
    }

    #[test]
    fn a_label_with_inner_newlines_stays_on_one_line() {
        let text = question(Risk::Delete, Some("Delete\nforever"));
        assert!(!text.contains('\n'));
        assert!(text.contains("\"Deleteforever\""));
    }

    #[test]
    fn a_label_of_only_control_characters_gets_the_key_combination_wording() {
        let text = question(Risk::Pay, Some("\u{7}\u{1b}"));
        assert_eq!(text, "OpenSkyDrive wants to pay with a key combination. Allow it?");
    }

    #[test]
    fn a_blank_label_gets_the_key_combination_wording() {
        for label in [Some(""), Some("   "), Some("\n\t "), None] {
            assert_eq!(
                question(Risk::Delete, label),
                "OpenSkyDrive wants to delete with a key combination. Allow it?",
                "{label:?}"
            );
        }
    }

    #[test]
    fn a_multibyte_label_is_counted_in_characters_not_bytes() {
        let sixty = "é".repeat(60);
        let text = question(Risk::Buy, Some(&sixty));
        assert!(text.contains(&format!("\"{sixty}\"")));
        assert!(!text.contains('…'));

        let sixty_one = "日".repeat(61);
        let text = question(Risk::Buy, Some(&sixty_one));
        assert!(text.contains(&format!("\"{}…\"", "日".repeat(60))));
    }

    #[test]
    fn the_cut_never_splits_a_character() {
        let label = format!("{}👍👍", "a".repeat(59));
        let text = question(Risk::Buy, Some(&label));
        assert!(text.contains(&format!("\"{}👍…\"", "a".repeat(59))));
    }

    #[test]
    fn control_characters_count_toward_neither_the_limit_nor_the_ellipsis() {
        let label = format!("{}\u{7}", "a".repeat(60));
        let text = question(Risk::Pay, Some(&label));
        assert!(text.contains(&format!("\"{}\"", "a".repeat(60))));
        assert!(!text.contains('…'));
    }

    #[test]
    fn every_risk_is_named_in_its_question() {
        let all = [
            (Risk::Pay, "pay"),
            (Risk::Buy, "buy or order"),
            (Risk::Enroll, "enroll"),
            (Risk::Subscribe, "subscribe"),
            (Risk::Send, "send"),
            (Risk::Delete, "delete"),
            (Risk::Transfer, "transfer money"),
            (Risk::Donate, "donate"),
        ];
        for (risk, words) in all {
            assert_eq!(risk.describe(), words);
            assert!(question(risk, Some("Go")).contains(&format!("wants to {words} by clicking")));
            assert!(question(risk, None).contains(&format!("wants to {words} with a key")));
        }
    }

    #[test]
    fn every_risk_is_reachable_from_a_label() {
        let english: Vec<Risk> = RISKY_WORDS.iter().map(|(_, risk)| *risk).collect();
        let italian: Vec<Risk> = RISKY_WORDS_ITALIAN.iter().map(|(_, risk)| *risk).collect();
        for risk in [
            Risk::Pay,
            Risk::Buy,
            Risk::Enroll,
            Risk::Subscribe,
            Risk::Send,
            Risk::Delete,
            Risk::Transfer,
            Risk::Donate,
        ] {
            assert!(english.contains(&risk), "{risk:?} in English");
            assert!(italian.contains(&risk), "{risk:?} in Italian");
        }
    }

    #[test]
    fn a_modifier_held_down_counts_with_the_press() {
        let chord = |text: &str| KeyChord::parse(text).expect("a valid chord");
        let command = Modifiers { command: true, ..Modifiers::default() };
        let shift = Modifiers { shift: true, ..Modifiers::default() };
        assert_eq!(risk_in_keys(&chord("return"), command), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("delete"), command), Some(Risk::Delete));
        assert_eq!(risk_in_keys(&chord("cmd+d"), shift), Some(Risk::Send));
        assert_eq!(risk_in_keys(&chord("return"), shift), None);
    }

    #[test]
    fn return_and_space_work_the_focused_control_unless_a_modifier_changes_them() {
        let chord = |text: &str| KeyChord::parse(text).expect("a valid chord");
        let none = Modifiers::default();
        assert!(is_activating_key(&chord("return"), none));
        assert!(is_activating_key(&chord("space"), none));
        assert!(is_activating_key(&chord("shift+return"), none));
        assert!(!is_activating_key(&chord("tab"), none));
        assert!(!is_activating_key(&chord("ctrl+space"), none));
        let option = Modifiers { option: true, ..Modifiers::default() };
        assert!(!is_activating_key(&chord("return"), option));
    }

    #[test]
    fn invisible_and_direction_characters_never_reach_the_chip() {
        let text = question(Risk::Pay, Some("Can\u{202E}cel\u{200B} now\u{2028}x"));
        assert_eq!(text, "OpenSkyDrive wants to pay by clicking \"Cancel nowx\". Allow it?");
        assert_eq!(
            question(Risk::Pay, Some("\u{200B}\u{FEFF}")),
            "OpenSkyDrive wants to pay with a key combination. Allow it?"
        );
    }

    #[test]
    fn a_target_that_could_not_be_read_gets_its_own_question() {
        let text = question(Risk::Unread, Some("ignored"));
        assert_eq!(text, "OpenSkyDrive could not read what this step would click or press. Allow it?");
        assert_eq!(risk_in_label("could not check"), None);
    }

    #[test]
    fn an_invisible_character_inside_a_word_does_not_hide_it() {
        assert_eq!(risk_in_label("Sub\u{00AD}scribe"), Some(Risk::Subscribe));
        assert_eq!(risk_in_label("Pay\u{200B}ments"), Some(Risk::Pay));
    }

    #[test]
    fn submitting_posting_and_removing_are_risky() {
        assert_eq!(risk_in_label("Submit application"), Some(Risk::Send));
        assert_eq!(risk_in_label("Post"), Some(Risk::Send));
        assert_eq!(risk_in_label("Publish"), Some(Risk::Send));
        assert_eq!(risk_in_label("Remove account"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Discard draft"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Posts"), None);
    }

    #[test]
    fn checking_out_and_prices_are_buying() {
        assert_eq!(risk_in_label("Check out"), Some(Risk::Buy));
        assert_eq!(risk_in_label("$4.99"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Get it for £20"), Some(Risk::Buy));
        assert_eq!(risk_in_label("Move to Bin"), Some(Risk::Delete));
        assert_eq!(risk_in_label("Check the outline"), None);
        assert_eq!(risk_in_label("Costs in $"), None);
    }

    #[test]
    fn chat_apps_are_known_by_their_bundle_id() {
        assert!(is_messaging_app("com.tinyspeck.slackmacgap"));
        assert!(is_messaging_app("com.apple.MobileSMS"));
        assert!(!is_messaging_app("com.apple.Safari"));
        assert!(!is_messaging_app(""));
    }

    #[test]
    fn a_plain_delete_is_told_apart_from_a_command_delete() {
        let chord = |text: &str| KeyChord::parse(text).expect("a valid chord");
        let none = Modifiers::default();
        assert!(is_plain_delete(&chord("delete"), none));
        assert!(is_plain_delete(&chord("forwarddelete"), none));
        assert!(!is_plain_delete(&chord("cmd+delete"), none));
        assert!(!is_plain_delete(&chord("return"), none));
        assert!(is_deleting_focus("AXTable") && is_deleting_focus("AXGrid") && is_deleting_focus("AXGroup"));
        assert!(!is_deleting_focus("AXTextField") && !is_deleting_focus("AXTextArea"));
        assert!(is_messaging_app("org.whispersystems.signal-desktop"));
    }
}
