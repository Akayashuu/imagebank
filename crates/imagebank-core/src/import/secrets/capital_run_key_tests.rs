use super::{Redaction, scrub_text};

const MARKER: &str = "Zq7LeakMark";

fn scrub(text: &str) -> String {
    scrub_text(text, &mut Redaction::default())
}

const CAPITAL_RUN_KEYS: [&str; 6] = [
    "PASSWORDValue: ",
    "TOKENId: ",
    "APIKEYValue: ",
    "PASSWORDHash: ",
    "SECRETSValue: ",
    "\"PWDHash\": \"",
];

#[test]
fn an_all_caps_secret_word_followed_by_a_camel_word_names_a_key() {
    let leaking: Vec<String> = CAPITAL_RUN_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn an_all_caps_word_that_only_starts_with_a_secret_word_does_not_name_a_key() {
    for text in ["TOKENizer: bpe", "URLValue: kept", "HTTPServer: kept"] {
        assert_eq!(scrub(text), text);
    }
}

const LONE_CAPITAL_KEYS: [&str; 19] = [
    "PASSWORDA: ",
    "TOKENX=",
    "SECRETZ: ",
    "DB_PASSWORDB=",
    "API_KEYA=",
    "DBPASSX: ",
    "MYPWDX: ",
    "TOKENE: ",
    "TOKENSX: ",
    "COMPASSX: ",
    "\"PASSWORDA\": \"",
    "PASSWORDA   = ",
    "PASSWORDA_OLD: ",
    "PASSWORDA2: ",
    "PASSWORDAValue: ",
    "TOKEN\u{200b}X: ",
    "PASSWORDA\u{02cd}: ",
    "PASSWORDA\u{30fc}: ",
    "PASSWORDA \u{02cd}: ",
];

#[test]
fn an_all_caps_secret_word_followed_by_a_lone_capital_names_a_key() {
    let leaking: Vec<String> = LONE_CAPITAL_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn an_all_caps_word_that_continues_a_secret_word_past_one_capital_does_not_name_a_key() {
    for text in [
        "TOKENIZER: bpe",
        "TOKENIZERS: two",
        "TOKENISE: yes",
        "TOKENISER: bpe",
        "TOKENIZED: yes",
        "SECRETARY: Ann",
        "SECRETARIES: two",
        "PASSPORT: blue",
        "PASSAGE: north",
        "PASSENGERS: four",
        "PASSWORDLESS: true",
        "COMPASSION: some",
        "IMPASSE: none",
        "IMPASSES: none",
        "PASSWORDS\u{02cd}A: north",
    ] {
        assert_eq!(scrub(text), text);
    }
}

#[test]
fn a_lone_capital_after_a_secret_word_does_not_reach_past_the_next_word() {
    let text = "my PASSWORDA note, nothing more";
    assert_eq!(scrub(text), text);
}

const FIELD_KEYS: [&str; 41] = [
    "PASSWORDHASH: ",
    "APIKEYID: ",
    "TOKENKEY: ",
    "SECRETHASH: ",
    "PWDHASH: ",
    "PASSHASH=",
    "DB_PASSKEY=",
    "API_KEYID: ",
    "AUTHORIZATIONSTRING: ",
    "PASSWORDHASHES: ",
    "PASSWORDHASHB: ",
    "TOKENIDValue: ",
    "\"PASSWORDSALT\": \"",
    "PASSWORDH\u{0410}SH: ",
    "passwordhash: ",
    "secretkeyid=",
    "tokenvalue: ",
    "secretcode: ",
    "TOKENDATA: ",
    "SECRETFILE: ",
    "tokenpath: ",
    "PASSWORDTEXT: ",
    "TOKENURL: ",
    "tokensfile: ",
    "SECRETSFILE: ",
    "secretsurl=",
    "passwordshash: ",
    "API_KEYSFILE: ",
    "passeshash: ",
    "PWDSFILE: ",
    "tokenkeyvalue: ",
    "TOKENKEYVALUE: ",
    "passwordfilename: ",
    "passwordfilenames: ",
    "TOKENNAME: ",
    "secretname: ",
    "PASSFILENAME=",
    "pwdshashvalue=",
    "TOKENSKEYVALUE: ",
    "authorizationsstringstring: ",
    "authorizationesstringstring: ",
];

#[test]
fn a_secret_word_glued_to_the_name_of_one_of_its_fields_names_a_key() {
    let leaking: Vec<String> = FIELD_KEYS
        .iter()
        .map(|key| format!("{key}{MARKER}"))
        .filter(|text| scrub(text).contains(MARKER))
        .collect();
    assert_eq!(leaking, Vec::<String>::new());
}

#[test]
fn a_field_word_that_no_secret_word_is_glued_to_does_not_name_a_key() {
    for text in [
        "TOKENIDEA: some",
        "TOKENKEYBOARD: azerty",
        "COMPASSDATA: north",
        "the token value: five",
        "token sid: five",
        "API token SID: five",
        "password sid: five",
        "authorization esid: five",
        "pass text: north",
        "FILEHASH: abc",
        "PASSWORDAB: kept",
        "COMPASSFILENAME: north",
        "compasseshash: north",
        "the token keyvalue: five",
        "the tokens filename: list",
        "TOKENIZERNAME: bpe",
        "SECRETARYNAME: Ann",
        "PASSPORTFILE: scan",
    ] {
        assert_eq!(scrub(text), text);
    }
}
