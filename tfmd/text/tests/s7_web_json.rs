// tfmd - The Free Multivalue Database. Copyright (c) Donald Montaine.
// Licensed under the BSD 2-Clause License (SPDX-License-Identifier: BSD-2-Clause); the full text is in LICENSE.
// Written in a clean room from a behavioural specification; contains no GPL or other copyleft code.

//! Base64, URL and HTML helpers, and JSON with dynamic arrays (design section 7; the canonical
//! form is `cleanroom/modules/conv/spec.md` section 8).

use text::encode::*;
use text::json::*;
use text::{marks as m, Error};

#[test]
fn s7_base64_rfc4648_vectors() {
    let v: &[(&str, &str)] = &[
        ("", ""),
        ("f", "Zg=="),
        ("fo", "Zm8="),
        ("foo", "Zm9v"),
        ("foob", "Zm9vYg=="),
        ("fooba", "Zm9vYmE="),
        ("foobar", "Zm9vYmFy"),
    ];
    for (plain, enc) in v {
        assert_eq!(base64_encode(plain.as_bytes()), *enc);
        assert_eq!(base64_decode(enc).unwrap(), plain.as_bytes());
    }
    assert_eq!(base64_encode(&[0xFF, 0xEF]), "/+8=");
    assert_eq!(base64url_encode(&[0xFF, 0xEF]), "_-8");
    assert_eq!(base64url_decode("_-8").unwrap(), vec![0xFF, 0xEF]);
}

#[test]
fn s7_base64_decoder_is_strict() {
    for bad in ["Zg=", "Zg", "Zm9v=", "Z===", "Zm 9v", "Zm9v\n", "Zh==", "Zm9", "@@@@", "Zg==Zg=="] {
        assert!(matches!(base64_decode(bad), Err(Error::Encoding(_))), "{bad:?}");
    }
    for bad in ["Zg==", "Zh", "Z", "Zm9v+"] {
        assert!(base64url_decode(bad).is_err(), "{bad:?}");
    }
}

#[test]
fn s7_base64_round_trips_all_byte_values() {
    let all: Vec<u8> = (0..=255).collect();
    for n in 0..all.len() {
        let enc = base64_encode(&all[..n]);
        assert_eq!(base64_decode(&enc).unwrap(), &all[..n]);
        let enc = base64url_encode(&all[..n]);
        assert_eq!(base64url_decode(&enc).unwrap(), &all[..n]);
    }
}

#[test]
fn s7_url_encoding() {
    assert_eq!(url_encode("a b/é?x=1&y=~._-"), "a%20b%2F%C3%A9%3Fx%3D1%26y%3D~._-");
    assert_eq!(url_decode("a%20b%2F%C3%A9").unwrap(), "a b/é");
    assert_eq!(url_decode("a+b").unwrap(), "a+b");
    assert_eq!(url_decode("%e2%82%ac").unwrap(), "€");
    assert!(url_decode("%zz").is_err());
    assert!(url_decode("%4").is_err());
    assert!(url_decode("%").is_err());
    assert!(url_decode("%C3").is_err(), "a lone lead byte is not UTF-8");
    for s in ["", "plain", "é€😀 &=/?", "\u{1d}\u{1e}"] {
        assert_eq!(url_decode(&url_encode(s)).unwrap(), s);
    }
}

#[test]
fn s7_html_escaping() {
    assert_eq!(html_escape("<a href=\"x\">Tom & 'Jerry'</a>"), "&lt;a href=&quot;x&quot;&gt;Tom &amp; &#39;Jerry&#39;&lt;/a&gt;");
    assert_eq!(html_unescape("&lt;b&gt; &amp; &quot;q&quot; &apos;"), "<b> & \"q\" '");
    assert_eq!(html_unescape("&#65;&#x42;&#X43;&#8364;"), "ABC€");
    assert_eq!(html_unescape("&bogus; &amp"), "&bogus; &amp");
    assert_eq!(html_unescape("a & b"), "a & b");
    assert_eq!(html_unescape("&#xD800;"), "&#xD800;");
    for s in ["", "a<b>&\"'c", "é€ & <😀>"] {
        assert_eq!(html_unescape(&html_escape(s)), s);
    }
}

#[test]
fn s7_json_parser_accepts_rfc8259() {
    for ok in ["null", "true", "false", "0", "-0", "1.5", "1e10", "-1.5E-3", "\"x\"", "[]", "{}", " [1 , 2 ] ", "{\"a\":[1,{\"b\":null}]}", "\"\\u00e9\\ud83d\\ude00\\n\\/\""] {
        assert!(parse(ok).is_ok(), "{ok:?}");
    }
    assert_eq!(parse("\"\\u00e9\\ud83d\\ude00\"").unwrap(), Json::Str("é😀".into()));
    assert_eq!(parse("1.50").unwrap(), Json::Num("1.50".into()));
}

#[test]
fn s7_json_parser_refuses_the_rest() {
    for bad in ["", "nul", "01", "1.", ".5", "+1", "[1,]", "[1 2]", "{\"a\"}", "{a:1}", "'x'", "\"\\x\"", "\"\\ud800\"", "\"\\udc00\"", "\"a\nb\"", "[", "\"abc", "1 2", "[1]]", "NaN"] {
        assert!(matches!(parse(bad), Err(Error::Json(_)) | Err(Error::InvalidUtf8 { .. })), "{bad:?}");
    }
    let deep = "[".repeat(200) + &"]".repeat(200);
    assert!(parse(&deep).is_err());
    let ok = "[".repeat(100) + &"]".repeat(100);
    assert!(parse(&ok).is_ok());
}

#[test]
fn s7_json_string_escaping_is_the_canonical_rule() {
    let mut s = String::new();
    write_string(&mut s, "a\"b\\c\n\t\u{0}\u{1a}\u{1f}\u{7f}é😀/");
    assert_eq!(s, "\"a\\\"b\\\\c\\u000a\\u0009\\u0000\\u001a\\u001f\\u007fé😀/\"");
    assert_eq!(parse(&s).unwrap(), Json::Str("a\"b\\c\n\t\u{0}\u{1a}\u{1f}\u{7f}é😀/".into()));
}

#[test]
fn s8_canonical_fields_form_spec_examples() {
    assert_eq!(to_json_fields(""), "[[[\"\"]]]");
    assert_eq!(to_json_fields("a"), "[[[\"a\"]]]");
    assert_eq!(to_json_fields(&m("^^")), "[[[\"\"]],[[\"\"]],[[\"\"]]]");
    assert_eq!(to_json_fields(&m("ends with vm]")), "[[[\"ends with vm\"],[\"\"]]]");
    assert_eq!(to_json_fields(&m("]\\")), "[[[\"\"],[\"\",\"\"]]]");
    assert_eq!(to_json_fields(&m("text{T}more^x")), "[[[\"text\\u001amore\"]],[[\"x\"]]]");
    assert_eq!(to_json_fields(&m("a{I}b")), "[[[\"a\\u001cb\"]]]");
    assert_eq!(
        to_json_fields(&m("Alpha^b1]b2]b3^c1\\c2]c3")),
        "[[[\"Alpha\"]],[[\"b1\"],[\"b2\"],[\"b3\"]],[[\"c1\",\"c2\"],[\"c3\"]]]"
    );
}

#[test]
fn s8_canonical_fields_form_round_trips() {
    for da in ["", "a", "^^", "]", "\\", "a^b]c\\d", "é^€]😀\\\"\\\\", "x{T}y{I}z^"] {
        let da = m(da);
        let j = to_json_fields(&da);
        assert_eq!(from_json_fields(&j).unwrap(), da, "{j}");
    }
}

#[test]
fn s8_canonical_reader_refuses_non_canonical() {
    for bad in [
        "[]",
        "[[]]",
        "[[[]]]",
        "[[[1]]]",
        "[[\"a\"]]",
        "\"a\"",
        "{}",
        "[[[\"a\\u001db\"]]]",
        "[[[\"a\\u001eb\"]]]",
        "[[[\"a\\u001fb\"]]]",
        "[[[\"a\"]],]",
        "[[[\"a\"],[]]]",
    ] {
        assert!(matches!(from_json_fields(bad), Err(Error::Json(_))), "{bad:?}");
    }
    // escapes other than the canonical ones are fine to read
    assert_eq!(from_json_fields("[[[\"\\u00e9\\n\"]]]").unwrap(), "é\n");
    assert_eq!(from_json_fields(" [ [ [ \"a\" ] ] ] ").unwrap(), "a");
}

#[test]
fn s7_json_to_array_loose_mapping() {
    assert_eq!(json_to_array("\"x\"").unwrap(), "x");
    assert_eq!(json_to_array("12.50").unwrap(), "12.50");
    assert_eq!(json_to_array("null").unwrap(), "");
    assert_eq!(json_to_array("true").unwrap(), "1");
    assert_eq!(json_to_array("false").unwrap(), "0");
    assert_eq!(json_to_array("[\"a\",\"b\",1]").unwrap(), m("a^b^1"));
    assert_eq!(json_to_array("[\"a\",[\"b1\",\"b2\"],null]").unwrap(), m("a^b1]b2^"));
    assert_eq!(json_to_array("[[[\"x\",\"y\"],\"z\"],[]]").unwrap(), m("x\\y]z^"));
    assert_eq!(json_to_array("[]").unwrap(), "");
    assert_eq!(json_to_array("[\"é€\"]").unwrap(), "é€");
}

#[test]
fn s7_json_to_array_is_loud_about_what_does_not_fit() {
    for bad in ["{}", "{\"a\":1}", "[{\"a\":1}]", "[[{\"a\":1}]]", "[[[{}]]]", "[[[[1]]]]", "[\"a\\u001db\"]", "[\"a\\u001eb\"]", "[\"a\\u001fb\"]", "["] {
        assert!(json_to_array(bad).is_err(), "{bad:?}");
    }
    // text and item marks are data and pass
    assert_eq!(json_to_array("[\"a\\u001ab\\u001cc\"]").unwrap(), m("a{T}b{I}c"));
}

#[test]
fn s7_array_to_json_is_the_canonical_form() {
    assert_eq!(array_to_json(&m("a^b")), "[[[\"a\"]],[[\"b\"]]]");
    let j = parse(&array_to_json(&m("a^b]c"))).unwrap();
    assert_eq!(j.to_text(), "[[[\"a\"]],[[\"b\"],[\"c\"]]]");
}
