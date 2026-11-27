use super::{Redaction, scrub_text};

const HEX_32: &str = "0a1b2c3d4e5f60718293a4b5c6d7e8f9";
const MIXED_40: &str = "Zq7LeakMark9RtYv9BnKx3HdQw4Ez5Sx6Dc7Fv8G";

fn scrubbed(text: &str) -> String {
    let mut findings = Redaction::default();
    scrub_text(text, &mut findings)
}

fn prefixed_tokens() -> Vec<String> {
    vec![
        format!("npm_{}", &MIXED_40[..36]),
        format!("pypi-AgEIcHlwaS5vcmc{MIXED_40}"),
        format!("SG.{}.{}", &MIXED_40[..22], &MIXED_40[..40]),
        format!("ya29.a0{MIXED_40}"),
        format!("dop_v1_{HEX_32}{HEX_32}"),
        format!("doo_v1_{HEX_32}{HEX_32}"),
        format!("glsa_{}_{}", &MIXED_40[..32], &HEX_32[..8]),
        format!("glc_{MIXED_40}="),
        format!("MTA5NzQ2NzM2NjU0NzgwODI2Nw.GhLm7q.{}", &MIXED_40[..38]),
        format!("xoxe-1-{MIXED_40}"),
        format!("xapp-1-A0{MIXED_40}"),
        format!("glrt-{}", &MIXED_40[..20]),
        format!("gldt-{}", &MIXED_40[..20]),
        format!("ASIA{}", "Q7LZ3K5RTYV9BNXHDW4E"),
        format!("shpat_{HEX_32}"),
        format!("sq0atp-{}", &MIXED_40[..22]),
        format!("hvs.{}", &MIXED_40[..30]),
        format!("dp.pt.{}", &MIXED_40[..40]),
        format!("PMAK-{}-{}", &HEX_32[..24], "0a1b2c3d4e5f60718293a4b5c6d7e8f9a0"),
        format!("lin_api_{MIXED_40}"),
        format!("pscale_tkn_{}", &MIXED_40[..32]),
        format!("dckr_pat_{}", &MIXED_40[..27]),
        format!("ATATT3xFfGF0{MIXED_40}{MIXED_40}"),
        format!("GOCSPX-{}", &MIXED_40[..28]),
        format!("whsec_{}", &MIXED_40[..32]),
        format!("sntrys_eyJ{MIXED_40}"),
        format!("NRAK-{}", "Q7LZ3K5RTYV9BNXHDW4E12345AB"),
        format!("AGE-SECRET-KEY-1{}", "Q7LZ3K5RTYV9BNXHDW4E".repeat(3)),
        format!("dapi{HEX_32}"),
        format!("key-{HEX_32}"),
        format!("SK{HEX_32}"),
        format!("sk.eyJ1Ijoi{}.{}", &MIXED_40[..24], &MIXED_40[..22]),
        format!("pul-{HEX_32}{}", &HEX_32[..8]),
        format!("figd_{MIXED_40}"),
        format!("ntn_12345678901{}", &MIXED_40[..35]),
        format!("sbp_{HEX_32}{}", &HEX_32[..8]),
        format!("r8_{}", &MIXED_40[..37]),
        format!("gsk_{MIXED_40}{}", &MIXED_40[..12]),
        format!("pplx-{HEX_32}{}", &HEX_32[..16]),
        format!("xai-{MIXED_40}{MIXED_40}"),
        format!("lsv2_pt_{HEX_32}_{}", &HEX_32[..10]),
        format!("rubygems_{HEX_32}{}", &HEX_32[..16]),
        format!("HRKU-AA{MIXED_40}{}", &MIXED_40[..18]),
        format!("123456789:AA{}", &MIXED_40[..33]),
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
    let token = format!("123456789:AA{}", &MIXED_40[..33]);
    let clean = scrubbed(&format!("https://api.telegram.org/bot{token}/getMe"));
    assert!(!clean.contains(&MIXED_40[..20]), "{clean}");
}

#[test]
fn an_azure_connection_string_loses_its_account_key() {
    let clean = scrubbed(&format!(
        "DefaultEndpointsProtocol=https;AccountName=art;AccountKey={MIXED_40}==;EndpointSuffix=core.windows.net"
    ));
    assert!(!clean.contains(MIXED_40), "{clean}");
    let clean = scrubbed(&format!(
        "Endpoint=sb://art.servicebus.windows.net/;SharedAccessKeyName=root;SharedAccessKey={MIXED_40}="
    ));
    assert!(!clean.contains(MIXED_40), "{clean}");
}

#[test]
fn a_sas_signature_is_redacted() {
    let clean = scrubbed(&format!(
        "https://art.blob.core.windows.net/c/a.png?sv=2022-11-02&ss=b&sig={}%2B{}%3D",
        &MIXED_40[..20],
        &MIXED_40[20..]
    ));
    assert!(!clean.contains(&MIXED_40[..20]), "{clean}");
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
