use super::{Redaction, scrub_text};

const HEX_32: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f9";
const MIXED_40: &str = "Zq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc7Fv8G";

fn scrubbed(text: &str) -> String {
    let mut findings = Redaction::default();
    scrub_text(text, &mut findings)
}

fn mixed(length: usize) -> String {
    MIXED_40.chars().take(length).collect()
}

fn mixed_after(skipped: usize) -> String {
    MIXED_40.chars().skip(skipped).collect()
}

fn hex(length: usize) -> String {
    HEX_32.chars().take(length).collect()
}

fn prefixed_tokens() -> Vec<String> {
    vec![
        format!("npm_{}", mixed(36)),
        format!("pypi-AgEIcHlwaS5vcmc{MIXED_40}"),
        format!("SG.{}.{}", mixed(22), mixed(40)),
        format!("ya29.a0{MIXED_40}"),
        format!("dop_v1_{HEX_32}{HEX_32}"),
        format!("doo_v1_{HEX_32}{HEX_32}"),
        format!("glsa_{}_{}", mixed(32), hex(8)),
        format!("glc_{MIXED_40}="),
        format!("MTA5NzQ2NzM2NjU0NzgwODI2Nw.GhLm7q.{}", mixed(38)),
        format!("xoxe-1-{MIXED_40}"),
        format!("xapp-1-A0{MIXED_40}"),
        format!("glrt-{}", mixed(20)),
        format!("gldt-{}", mixed(20)),
        format!("ASIA{}", "Q7LZ3K5RTYV9BNXH"),
        format!("shpat_{HEX_32}"),
        format!("sq0atp-{}", mixed(22)),
        format!("hvs.{}", mixed(30)),
        format!("dp.pt.{}", mixed(40)),
        format!("PMAK-{}-{}", hex(24), "0a1b2c3d4e5f60718293a4b5c6d7e8f9a0"),
        format!("lin_api_{MIXED_40}"),
        format!("pscale_tkn_{}", mixed(32)),
        format!("dckr_pat_{}", mixed(27)),
        format!("ATATT3xFfGF0{MIXED_40}{MIXED_40}"),
        format!("GOCSPX-{}", mixed(28)),
        format!("whsec_{}", mixed(32)),
        format!("sntrys_eyJ{MIXED_40}"),
        format!("NRAK-{}", "Q7LZ3K5RTYV9BNXHDW4E12345AB"),
        format!("AGE-SECRET-KEY-1{}", "Q7LZ3K5RTYV9BNXHDW4E".repeat(3)),
        format!("dapi{HEX_32}"),
        format!("key-{HEX_32}"),
        format!("SK{HEX_32}"),
        format!("sk.eyJ1Ijoi{}.{}", mixed(24), mixed(22)),
        format!("pul-{HEX_32}{}", hex(8)),
        format!("figd_{MIXED_40}"),
        format!("ntn_12345678901{}", mixed(35)),
        format!("sbp_{HEX_32}{}", hex(8)),
        format!("r8_{}", mixed(37)),
        format!("gsk_{MIXED_40}{}", mixed(12)),
        format!("pplx-{HEX_32}{}", hex(16)),
        format!("xai-{MIXED_40}{MIXED_40}"),
        format!("lsv2_pt_{HEX_32}_{}", hex(10)),
        format!("rubygems_{HEX_32}{}", hex(16)),
        format!("HRKU-AA{MIXED_40}{}", mixed(18)),
        format!("123456789:AA{}", mixed(33)),
    ]
}

#[test]
fn common_prefixed_tokens_are_redacted_in_prose() {
    let leaked: Vec<String> = prefixed_tokens()
        .into_iter()
        .filter(|token| scrubbed(&format!("deploy with {token} tonight")).contains(token.as_str()))
        .collect();
    assert!(leaked.is_empty(), "kept in clear: {leaked:?}");
}

#[test]
fn a_token_in_a_url_path_is_redacted() {
    let token = format!("123456789:AA{}", mixed(33));
    let clean = scrubbed(&format!("https://api.telegram.org/bot{token}/getMe"));
    assert!(!clean.contains(&mixed(20)), "{clean}");
}

#[test]
fn an_azure_connection_string_loses_its_account_key() {
    let clean = scrubbed(&format!(
        "DefaultEndpointsProtocol=https;AccountName=art;AccountKey={MIXED_40}==;EndpointSuffix=core.windows.net"
    ));
    assert!(!clean.contains(MIXED_40), "{clean}");
    let service_bus = scrubbed(&format!(
        "Endpoint=sb://art.servicebus.windows.net/;SharedAccessKeyName=root;SharedAccessKey={MIXED_40}="
    ));
    assert!(!service_bus.contains(MIXED_40), "{service_bus}");
}

#[test]
fn a_sas_signature_is_redacted() {
    let clean = scrubbed(&format!(
        "https://art.blob.core.windows.net/c/a.png?sv=2022-11-02&ss=b&sig={}%2B{}%3D",
        mixed(20),
        mixed_after(20)
    ));
    assert!(!clean.contains(&mixed(20)), "{clean}");
}

#[test]
fn prompts_near_the_new_prefixes_are_not_touched() {
    for text in [
        "npm_config_cache and pypi-compatible mirrors",
        "an Asian garden, ASIAN-FUSION-STYLE poster",
        "SG. Singapore skyline at dusk",
        "the key-frame of a fox, a sk.etch of a lamp",
        "a signal sign, single signature on a sigil",
        "sq0 robots, hvs.blue palette, glc_ fog",
        "MTV.Retro.Style poster 1980s",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn a_fixed_length_token_shape_does_not_eat_a_longer_word() {
    for text in [
        "ASIAPACIFICREGION2024 travel poster",
        "PMAK-0a1b2c3d4e5f60718293a4b5-0a1b2c3d4e5f60718293a4b5c6d7e8f9a0zz poster",
    ] {
        assert_eq!(scrubbed(text), text);
    }
}

#[test]
fn a_dotted_file_name_is_not_read_as_a_discord_token() {
    let text = "Nightcityskylineposterwide.v2_alt.highresolutionrenderfinalcut.png";
    assert_eq!(scrubbed(text), text);
}

#[test]
fn sig_as_a_prose_label_keeps_its_line() {
    let text = "sig: Monet style signature, signal flare";
    assert_eq!(scrubbed(text), text);
}

#[test]
fn a_sas_signature_parameter_loses_only_its_value() {
    assert_eq!(
        scrubbed("https://a.blob.core.windows.net/c?sv=2022&sig=Zq7Le%2BakMark9%3D&se=2030 now"),
        "https://a.blob.core.windows.net/c?sv=2022&sig=[redacted]&se=2030 now"
    );
    assert_eq!(scrubbed("x;sig=Zq7LeakMark9 done"), "x;sig=[redacted] done");
}

#[test]
fn a_discord_token_whose_snowflake_encodes_without_a_digit_is_redacted() {
    for token in [
        "MTAwMTAwMTAwMTAwMTAwMTAw.GabcDE.abcdefghijklmnopqrstuvwxyz0",
        "MTAwMTAwMTAwMTAwMTAwMTAwMQ.GabcDE.abcdefghijklmnopqrstuvwxyz0",
    ] {
        assert_eq!(scrubbed(&format!("bot {token} up")), "bot [redacted] up");
    }
}

#[test]
fn a_dotted_file_name_with_a_digit_is_not_read_as_a_discord_token() {
    let text = "Nightcityskylineposter2wide.v2_alt.highresolutionrenderfinalcut.png";
    assert_eq!(scrubbed(text), text);
}

#[test]
fn a_sas_signature_stops_before_a_closing_quote_or_bracket() {
    for (text, expected) in [
        (
            "open \"https://a/c?sv=1&sig=AbCdEfghIJ\" then a fox",
            "open \"https://a/c?sv=1&sig=[redacted]\" then a fox",
        ),
        (
            "{\"link\":\"https://a/c?sig=AbCdEfghIJ\"}",
            "{\"link\":\"https://a/c?sig=[redacted]\"}",
        ),
        (
            "see (https://a/c?sig=AbCdEfghIJ) or <https://a/c?sig=AbCd> or [https://a/c?sig=Ab]",
            "see (https://a/c?sig=[redacted]) or <https://a/c?sig=[redacted]> or [https://a/c?sig=[redacted]]",
        ),
        ("x='a?sig=AbCdEfghIJ' done", "x='a?sig=[redacted]' done"),
    ] {
        assert_eq!(scrubbed(text), expected);
    }
}
