use super::*;
use crate::library_index::{decode_nfo, parse_nfo};

#[test]
fn editing_lists_keeps_order_and_actor_metadata() {
    let old=br#"<movie><tag source="x">A</tag><tag>B</tag><actor><name>Old</name><thumb>image</thumb></actor><ratings><rating default="true"><value>6</value><votes>40</votes></rating></ratings></movie>"#;
    let patch = json!({"output_tags":["first","B","last"],"actress":["New"],"score":"9.1"});
    let edited = xml::edit(
        old,
        patch.as_object().unwrap(),
        &json!({"output_tags":[0,1,null],"actress":[0]}),
    )
    .unwrap()
    .unwrap();
    let text = decode_nfo(&edited).unwrap();
    assert!(text.contains(r#"<tag source="x">first</tag>"#));
    assert!(text.contains("<name>New</name><thumb>image"));
    assert!(text.contains("<value>9.1</value><votes>40</votes>"));
    assert_eq!(
        parse_nfo(&text).unwrap()["output_tags"],
        json!(["first", "B", "last"])
    );
    let reordered = xml::edit(old, patch.as_object().unwrap(), &Value::Null)
        .unwrap()
        .unwrap();
    assert_eq!(
        parse_nfo(&decode_nfo(&reordered).unwrap()).unwrap()["output_tags"],
        json!(["first", "B", "last"])
    );
}
#[test]
fn remap_preserves_encoding_and_skips_unrelated_nodes() {
    let rules: Vec<NfoRule> = serde_json::from_value(json!([
    {"id":"a","source":"abc","scope":"both","enabled":true,"action":"replace","target":"ABC"},
    {"id":"b","source":"abc","scope":"tag","enabled":false,"action":"remove","target":""},
    {"id":"c","source":"广告","scope":"tag","enabled":true,"action":"replace","target":"删除"},
    {"id":"d","source":"删除","scope":"tag","enabled":true,"action":"remove","target":""}
    ]))
    .unwrap();
    let table = Rules::new(&rules).unwrap();
    let s = "<movie>\r\n<tag><![CDATA[abc]]></tag><tag>广告</tag><other><tag>abc</tag></other><genre>广告</genre></movie>";
    let old: Vec<u8> = [255, 254]
        .into_iter()
        .chain(s.encode_utf16().flat_map(u16::to_le_bytes))
        .collect();
    let bytes = xml::remap(&old, &table).unwrap().0.unwrap();
    assert!(bytes.starts_with(&[255, 254]));
    assert_eq!(
        decode_nfo(&bytes).unwrap(),
        "<movie>\r\n<tag>ABC</tag><other><tag>abc</tag></other><genre>广告</genre></movie>"
    );
    assert!(xml::remap(&bytes, &table).unwrap().0.is_none());
    assert!(xml::remap(b"<movie><tag>", &table).is_err());
}
