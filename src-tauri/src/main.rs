// Prevents additional console window on Windows in release, DO NOT REMOVE!!
#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

fn main() {
    fadunar_lib::run()
}

#[cfg(test)]
mod tests {
    use fadunar_lib::core::{
        build_target_relative_path, extract_template_tokens, extract_work_id, reserve_target_dir,
        resolve_zip_entry_path, sanitize_path_segment, strip_html_tags, WorkId, WorkMetadata,
    };
    use fadunar_lib::metadata::{
        build_fallback_metadata, evaluate_completeness, merge_dlsite_fields,
        parse_dlsite_ajax_json, parse_dlsite_html, parse_fanza_html, MetadataIssueKind,
        ParsedWorkFields,
    };
    use std::fs;
    use std::path::{Path, PathBuf};

    #[test]
    fn extracts_work_ids_accurately() {
        assert_eq!(
            extract_work_id("[RJ123456] 作品.zip"),
            Some(WorkId::Dlsite("RJ123456".into()))
        );
        assert_eq!(
            extract_work_id("d_543210_archive.zip"),
            Some(WorkId::Fanza("d_543210".into()))
        );
        assert_eq!(
            extract_work_id("abcd001.zip"),
            Some(WorkId::Fanza("abcd001".into()))
        );
        assert_eq!(extract_work_id("backup2026.zip"), None);
        assert_eq!(extract_work_id("photo001.zip"), None);
        assert_eq!(extract_work_id("plain_file.zip"), None);
    }

    #[test]
    fn decodes_html_entities_and_strips_tags() {
        let raw = "<a>Author &amp; Co.</a>\n<span>&#039;Test&#x21;</span>";
        assert_eq!(strip_html_tags(raw), "Author & Co. 'Test!");
    }

    #[test]
    fn sanitizes_windows_path_segments() {
        assert_eq!(sanitize_path_segment("CON"), "_CON");
        assert_eq!(sanitize_path_segment("nul.txt"), "_nul.txt");
        assert_eq!(
            sanitize_path_segment("a:b/c\\d*e?f\"g<h>i|j.. "),
            "a_b_c_d_e_f_g_h_i_j"
        );
        assert_eq!(sanitize_path_segment(".."), "_");
    }

    #[test]
    fn template_skips_empty_segments_and_blocks_traversal() {
        let meta = WorkMetadata {
            circle: "Circle".into(),
            author: "$TITLE".into(),
            title: "MyWork".into(),
            date: "2026-01-01".into(),
            cv: "".into(),
            genre: "".into(),
            series: "".into(),
        };

        let rel = build_target_relative_path("$SERIES/$TITLE", "RJ123", &meta).unwrap();
        assert_eq!(rel, PathBuf::from("MyWork"));

        let rel_no_reexpand =
            build_target_relative_path("$AUTHOR/$TITLE", "RJ123", &meta).unwrap();
        assert_eq!(rel_no_reexpand, PathBuf::from("$TITLE").join("MyWork"));

        assert!(build_target_relative_path("../$TITLE", "RJ123", &meta).is_err());
        assert!(build_target_relative_path("C:/$TITLE", "RJ123", &meta).is_err());
    }

    #[test]
    fn blocks_zip_slip_entries() {
        let target = Path::new("C:\\output\\work");
        assert!(resolve_zip_entry_path(target, "../evil.txt").is_err());
        assert!(resolve_zip_entry_path(target, "a/../../evil.txt").is_err());
        assert!(resolve_zip_entry_path(target, "/etc/passwd").is_err());
        assert!(resolve_zip_entry_path(target, "C:\\evil.txt").is_err());
        assert!(resolve_zip_entry_path(target, "sub\\..\\..\\evil.txt").is_err());

        assert_eq!(
            resolve_zip_entry_path(target, "./audio/track01.wav").unwrap(),
            Some(target.join("audio").join("track01.wav"))
        );
        assert_eq!(resolve_zip_entry_path(target, ".").unwrap(), None);
    }

    #[test]
    fn reserves_unique_directories_under_skip_and_rename() {
        let temp_root = std::env::temp_dir().join(format!(
            "fadunar_test_{}",
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir_all(&temp_root).unwrap();

        let rel = Path::new("Circle").join("Work");
        let first = reserve_target_dir(&temp_root, &rel, "rename").unwrap();
        assert_eq!(first, Some(temp_root.join("Circle").join("Work")));

        let skipped = reserve_target_dir(&temp_root, &rel, "skip").unwrap();
        assert_eq!(skipped, None);

        let second = reserve_target_dir(&temp_root, &rel, "rename").unwrap();
        assert_eq!(second, Some(temp_root.join("Circle").join("Work (2)")));

        let _ = fs::remove_dir_all(&temp_root);
    }

    #[test]
    fn extracts_template_tokens_in_order_and_deduplicates() {
        assert_eq!(
            extract_template_tokens("$AUTHOR/$TITLE"),
            vec!["$AUTHOR", "$TITLE"]
        );
        assert_eq!(
            extract_template_tokens("[$CIRCLE] $TITLE$ID/$FOO/$CIRCLE/$CV"),
            vec!["$CIRCLE", "$TITLE", "$ID", "$CV"]
        );
        assert!(extract_template_tokens("fixed/folder/$UNKNOWN").is_empty());
    }

    #[test]
    fn parses_dlsite_ajax_json_shapes() {
        let valid_json = include_str!("../tests/fixtures/dlsite_ajax_valid.json");
        let parsed = parse_dlsite_ajax_json("RJ123456", valid_json).unwrap();
        assert_eq!(parsed.circle.as_deref(), Some("Alpha & Beta"));
        assert_eq!(parsed.title.as_deref(), Some("Sample \"Work\" '01'"));
        assert_eq!(parsed.date.as_deref(), Some("2025-04-01"));

        let obj_json = r#"{"RJ123456":{"maker_name":"CircleObj","work_name":"TitleObj","regist_date":"2026-01-02 00:00:00"}}"#;
        let obj_parsed = parse_dlsite_ajax_json("RJ123456", obj_json).unwrap();
        assert_eq!(obj_parsed.circle.as_deref(), Some("CircleObj"));
        assert_eq!(obj_parsed.title.as_deref(), Some("TitleObj"));
        assert_eq!(obj_parsed.date.as_deref(), Some("2026-01-02"));

        let empty_arr = include_str!("../tests/fixtures/dlsite_ajax_not_found.json");
        assert_eq!(
            parse_dlsite_ajax_json("RJ999999", empty_arr),
            Err(MetadataIssueKind::NotFoundPage)
        );
        assert_eq!(
            parse_dlsite_ajax_json("RJ999999", "[]"),
            Err(MetadataIssueKind::NotFoundPage)
        );
    }

    #[test]
    fn parses_dlsite_html_and_merges_with_ajax_precedence() {
        let valid_html = include_str!("../tests/fixtures/dlsite_work_valid.html");
        let html_fields = parse_dlsite_html(
            "https://www.dlsite.com/maniax/work/=/product_id/RJ123456.html",
            valid_html,
        )
        .unwrap();
        assert_eq!(html_fields.title.as_deref(), Some("テスト作品"));
        assert_eq!(html_fields.circle.as_deref(), Some("テストサークル"));
        assert_eq!(html_fields.author.as_deref(), Some("作者A"));
        assert_eq!(html_fields.date.as_deref(), Some("2025-01-05"));
        assert_eq!(html_fields.cv.as_deref(), Some("声優X / 声優Y"));
        assert_eq!(html_fields.genre.as_deref(), Some("音声 ASMR"));
        assert_eq!(html_fields.series.as_deref(), Some("テストシリーズ"));

        let ajax_fields = parse_dlsite_ajax_json(
            "RJ123456",
            include_str!("../tests/fixtures/dlsite_ajax_valid.json"),
        )
        .unwrap();
        let merged = merge_dlsite_fields(Some(ajax_fields), Some(html_fields));
        assert_eq!(merged.title.as_deref(), Some("Sample \"Work\" '01'"));
        assert_eq!(merged.circle.as_deref(), Some("Alpha & Beta"));
        assert_eq!(merged.date.as_deref(), Some("2025-04-01"));
        assert_eq!(merged.author.as_deref(), Some("作者A"));
        assert_eq!(merged.cv.as_deref(), Some("声優X / 声優Y"));

        let fallback_html = include_str!("../tests/fixtures/dlsite_work_missing_optional.html");
        let html_only = parse_dlsite_html(
            "https://www.dlsite.com/maniax/work/=/product_id/RJ777777.html",
            fallback_html,
        )
        .unwrap();
        let merged_html_only = merge_dlsite_fields(None, Some(html_only));
        assert_eq!(
            merged_html_only.title.as_deref(),
            Some("HTMLのみ作品 & Vol.1")
        );
        assert_eq!(merged_html_only.circle.as_deref(), Some("サークルB"));
        assert_eq!(merged_html_only.date.as_deref(), Some("2024-12-03"));
        assert_eq!(merged_html_only.author, None);
        assert_eq!(merged_html_only.cv, None);
        assert_eq!(merged_html_only.series, None);
        assert!(evaluate_completeness(&merged_html_only, "$AUTHOR/$TITLE").is_ok());
    }

    #[test]
    fn parses_fanza_html_including_parenthesized_titles() {
        let valid_html = include_str!("../tests/fixtures/fanza_work_valid.html");
        let valid = parse_fanza_html(
            "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_123456/",
            valid_html,
        )
        .unwrap();
        assert_eq!(valid.title.as_deref(), Some("FANZA通常作品"));
        assert_eq!(valid.circle.as_deref(), Some("FANZAサークル"));
        assert_eq!(valid.author.as_deref(), Some("原画家A"));
        assert_eq!(valid.date.as_deref(), Some("2025-02-14"));
        assert_eq!(valid.genre.as_deref(), Some("ボイス"));
        assert_eq!(valid.cv.as_deref(), Some("CV太郎"));
        assert_eq!(valid.series.as_deref(), Some("FANZAシリーズ"));

        let paren_html = include_str!("../tests/fixtures/fanza_work_paren_title.html");
        let paren = parse_fanza_html(
            "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_654321/",
            paren_html,
        )
        .unwrap();
        assert_eq!(paren.title.as_deref(), Some("タイトル (完全版)"));
        assert_eq!(paren.circle.as_deref(), Some("括弧サークル"));
        assert_eq!(paren.author.as_deref(), Some("著者B"));
        assert_eq!(paren.date.as_deref(), Some("2025-03-01"));
    }

    #[test]
    fn parses_fanza_ld_json_with_product_precedence_and_fallbacks() {
        let ld_html = include_str!("../tests/fixtures/fanza_work_ld_json.html");
        let parsed = parse_fanza_html(
            "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_111222/",
            ld_html,
        )
        .unwrap();
        assert_eq!(parsed.title.as_deref(), Some("テスト作品 & Vol.1"));
        assert_eq!(parsed.circle.as_deref(), Some("サークル(仮) 'EX'"));
        assert_eq!(parsed.author.as_deref(), Some("作者X"));
        assert_eq!(parsed.date.as_deref(), Some("2025-05-10"));
        assert_eq!(parsed.genre.as_deref(), Some("ボイス"));
        assert_eq!(parsed.cv.as_deref(), Some("声優A"));
        assert_eq!(parsed.series.as_deref(), Some("テストシリーズ"));
        assert!(evaluate_completeness(&parsed, "$AUTHOR/$TITLE").is_ok());

        // Broken Product JSON falls back cleanly to CDATA + trailing-semicolon BreadcrumbList
        let breadcrumb_only_html = r#"
        <html><head>
          <title>別表記タイトル</title>
          <script type="application/ld+json">{invalid json</script>
          <script type='application/ld+json' data-test="1">
            //<![CDATA[
              {"@type":"BreadcrumbList","itemListElement":[
                {"@type":"ListItem","item":{"@id":"https://www.dmm.co.jp/dc/doujin/-/list/=/article=maker/id=1/","name":"パンくず &amp; サークル"}},
                {"@type":"ListItem","item":{"@id":"https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_1/","name":"パンくず &#039;作品&#039;"}}
              ]};
            //]]>
          </script>
        </head></html>
        "#;
        let breadcrumb_parsed = parse_fanza_html(
            "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_1/",
            breadcrumb_only_html,
        )
        .unwrap();
        assert_eq!(
            breadcrumb_parsed.title.as_deref(),
            Some("パンくず '作品'")
        );
        assert_eq!(
            breadcrumb_parsed.circle.as_deref(),
            Some("パンくず & サークル")
        );

        // Sanitization-empty ("...") and missing brand fall back to <title> without overwriting Product title;
        // duplicate Product blocks obey first-valid-wins
        let partial_html = r#"
        <html><head>
          <title>TitleFromTag(CircleFromTag)｜FANZA同人</title>
          <script type="application/ld+json">
            {"@type":"Product","name":"FirstValidTitle","brand":{"@type":"Brand","name":"..."}}
          </script>
          <script type="application/ld+json">
            {"@type":"Product","name":"SecondTitleIgnored","brand":{"@type":"Brand","name":"   "}}
          </script>
        </head></html>
        "#;
        let partial_parsed = parse_fanza_html(
            "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_2/",
            partial_html,
        )
        .unwrap();
        assert_eq!(partial_parsed.title.as_deref(), Some("FirstValidTitle"));
        assert_eq!(partial_parsed.circle.as_deref(), Some("CircleFromTag"));
    }

    #[test]
    fn detects_age_gates_via_html_and_redirect_url() {
        let dlsite_gate = include_str!("../tests/fixtures/dlsite_age_gate.html");
        assert_eq!(
            parse_dlsite_html(
                "https://www.dlsite.com/maniax/work/=/product_id/RJ123456.html",
                dlsite_gate
            ),
            Err(MetadataIssueKind::AgeGateOrBlocked)
        );
        assert_eq!(
            parse_dlsite_html(
                "https://www.dlsite.com/maniax/age_check/=/product_id/RJ123456.html",
                "<title>Valid Lookalike [Circle] | DLsite</title>"
            ),
            Err(MetadataIssueKind::AgeGateOrBlocked)
        );

        let fanza_gate = include_str!("../tests/fixtures/fanza_age_gate.html");
        assert_eq!(
            parse_fanza_html(
                "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_123456/",
                fanza_gate
            ),
            Err(MetadataIssueKind::AgeGateOrBlocked)
        );
        assert_eq!(
            parse_fanza_html(
                "https://www.dmm.co.jp/age_check/=/declared=no/",
                "<title>Title(Circle)｜FANZA同人</title>"
            ),
            Err(MetadataIssueKind::AgeGateOrBlocked)
        );
        let ld_json_product = r#"<script type="application/ld+json">{"@type":"Product","name":"Title","brand":{"name":"Circle"}}</script>"#;
        assert_eq!(
            parse_fanza_html(
                "https://www.dmm.co.jp/age_check/=/declared=no/",
                ld_json_product
            ),
            Err(MetadataIssueKind::AgeGateOrBlocked)
        );
        assert_eq!(
            parse_fanza_html(
                "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_123456/",
                &format!("<p>あなたは18歳以上ですか？</p>{ld_json_product}")
            ),
            Err(MetadataIssueKind::AgeGateOrBlocked)
        );
        assert_eq!(
            parse_fanza_html(
                "https://www.dmm.co.jp/dc/doujin/-/detail/=/cid=d_123456/",
                &format!("<p>指定されたページが見つかりません</p>{ld_json_product}")
            ),
            Err(MetadataIssueKind::NotFoundPage)
        );
    }

    #[test]
    fn evaluates_completeness_and_sentinel_mapping() {
        let missing_core = ParsedWorkFields {
            title: Some("OnlyTitle".into()),
            circle: None,
            ..Default::default()
        };
        assert_eq!(
            evaluate_completeness(&missing_core, "$TITLE"),
            Err(MetadataIssueKind::CoreParseMiss)
        );

        let fields = ParsedWorkFields {
            title: Some("Title".into()),
            circle: Some("Circle".into()),
            author: None,
            date: None,
            cv: None,
            genre: Some("Audio".into()),
            series: None,
        };
        assert!(evaluate_completeness(&fields, "$AUTHOR/$GENRE/$TITLE").is_ok());
        assert_eq!(
            evaluate_completeness(&fields, "$SERIES/$CV/$SERIES/$DATE/$TITLE"),
            Err(MetadataIssueKind::TemplateFieldsMissing(vec![
                "$SERIES".into(),
                "$CV".into(),
                "$DATE".into()
            ]))
        );

        let meta = fields.into_work_metadata();
        assert_eq!(meta.author, "UnknownAuthor");
        assert_eq!(meta.date, "UnknownDate");
        assert_eq!(meta.circle, "Circle");
        assert_eq!(meta.cv, "");
        assert_eq!(meta.series, "");
        let rel = build_target_relative_path("$AUTHOR/$TITLE", "RJ123456", &meta).unwrap();
        assert_eq!(rel, PathBuf::from("Circle").join("Title"));
    }

    #[test]
    fn builds_fallback_metadata_cleanly() {
        let id_rj = WorkId::Dlsite("RJ123456".into());
        let with_id = build_fallback_metadata("[RJ123456] foo.ZIP", &id_rj);
        assert_eq!(with_id.title, "[RJ123456] foo");
        assert_eq!(with_id.circle, "UnknownCircle");
        assert_eq!(with_id.author, "UnknownAuthor");
        assert_eq!(with_id.date, "UnknownDate");

        let id_fanza = WorkId::Fanza("d_987654".into());
        let without_id = build_fallback_metadata("archive_name.zip", &id_fanza);
        assert_eq!(without_id.title, "archive_name [d_987654]");

        let empty_stem = build_fallback_metadata(".zip", &id_rj);
        assert_eq!(empty_stem.title, "RJ123456");
    }
}
