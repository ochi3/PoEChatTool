use serde_json::Value;

#[derive(Clone, Debug)]
pub struct Speaker {
    pub name: String,
    pub styles: Vec<String>,
}

pub fn parse(value: &Value) -> Result<Vec<Speaker>, String> {
    let list = value.as_array().ok_or("音声一覧の形式が不正です")?;
    let speakers: Vec<_> = list
        .iter()
        .filter_map(|speaker| {
            let name = speaker["name"].as_str()?.to_owned();
            let styles: Vec<_> = speaker["styles"]
                .as_array()?
                .iter()
                .filter_map(|style| style["name"].as_str().map(str::to_owned))
                .collect();
            if name.is_empty() || styles.is_empty() {
                None
            } else {
                Some(Speaker { name, styles })
            }
        })
        .collect();
    if speakers.is_empty() {
        Err("音声一覧が空です".into())
    } else {
        Ok(speakers)
    }
}

pub fn defaults() -> Vec<Speaker> {
    // 従来版の候補。接続後はエンジンが返す一覧へ置き換える。
    const DATA: &[(&str, &[&str])] = &[
        (
            "ずんだもん",
            &[
                "ノーマル",
                "あまあま",
                "ツンツン",
                "セクシー",
                "ささやき",
                "ヒソヒソ",
                "ヘロヘロ",
                "なみだめ",
            ],
        ),
        (
            "四国めたん",
            &[
                "ノーマル",
                "あまあま",
                "ツンツン",
                "セクシー",
                "ささやき",
                "ヒソヒソ",
            ],
        ),
        ("春日部つむぎ", &["ノーマル"]),
        (
            "中国うさぎ",
            &["ノーマル", "おどろき", "こわがり", "へろへろ"],
        ),
        ("雨晴はう", &["ノーマル"]),
        ("冥鳴ひまり", &["ノーマル"]),
        ("東北ずん子", &["ノーマル"]),
        ("東北きりたん", &["ノーマル"]),
        ("東北イタコ", &["ノーマル"]),
        ("栄田まめん", &["ノーマル"]),
        ("波音リツ", &["ノーマル", "クイーン"]),
        ("玄野武宏", &["ノーマル", "喜び", "ツンギレ", "悲しみ"]),
        (
            "白上虎太郎",
            &["ふつう", "わーい", "びくびく", "おこ", "びえーん"],
        ),
        (
            "青山龍星",
            &[
                "ノーマル",
                "熱血",
                "不機嫌",
                "喜び",
                "しっとり",
                "かなしみ",
                "ささやき",
            ],
        ),
        (
            "九州そら",
            &["ノーマル", "あまあま", "ツンツン", "セクシー", "ささやき"],
        ),
        (
            "もち子さん",
            &[
                "ノーマル",
                "セクシー／あん子",
                "泣き",
                "怒り",
                "喜び",
                "のんびり",
            ],
        ),
        ("剣崎雌雄", &["ノーマル"]),
        (
            "WhiteCUL",
            &["ノーマル", "たのしい", "かなしい", "びえーん"],
        ),
        (
            "後鬼",
            &["人間ver.", "ぬいぐるみver.", "人間（怒り）ver.", "鬼ver."],
        ),
        ("No.7", &["ノーマル", "アナウンス", "読み聞かせ"]),
        ("ちび式じい", &["ノーマル"]),
        ("櫻歌ミコ", &["ノーマル", "第二形態", "ロリ"]),
        ("小夜/SAYO", &["ノーマル"]),
        (
            "ナースロボ＿タイプＴ",
            &["ノーマル", "楽々", "恐怖", "内緒話"],
        ),
        ("†聖騎士 紅桜†", &["ノーマル"]),
        ("雀松朱司", &["ノーマル"]),
        ("麒ヶ島宗麟", &["ノーマル"]),
        ("春歌ナナ", &["ノーマル"]),
        (
            "猫使アル",
            &["ノーマル", "おちつき", "うきうき", "つよつよ", "へろへろ"],
        ),
        (
            "猫使ビィ",
            &["ノーマル", "おちつき", "人見知り", "つよつよ"],
        ),
        ("あいえるたん", &["ノーマル"]),
        (
            "満別花丸",
            &["ノーマル", "元気", "ささやき", "ぶりっ子", "ボーイ"],
        ),
        ("琴詠ニア", &["ノーマル"]),
        ("Voidoll", &["ノーマル"]),
        ("ずぼん子", &["ノーマル", "低血圧", "覚醒", "実況風"]),
        (
            "中部つるぎ",
            &["ノーマル", "怒り", "ヒソヒソ", "おどおど", "絶望と敗北"],
        ),
        ("離縁", &["ノーマル", "シリアス"]),
        ("黒沢冴白", &["ノーマル"]),
        (
            "ユーレイちゃん",
            &["ノーマル", "甘々", "哀しみ", "ささやき", "ツクモちゃん"],
        ),
    ];
    DATA.iter()
        .map(|(name, styles)| Speaker {
            name: (*name).into(),
            styles: styles.iter().map(|s| (*s).into()).collect(),
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn engine_catalog_keeps_new_characters_and_styles() {
        let result=parse(&serde_json::json!([{"name":"新キャラクター","styles":[{"name":"新スタイル","id":1000}]}])).unwrap();
        assert_eq!(result[0].name, "新キャラクター");
        assert_eq!(result[0].styles, ["新スタイル"]);
        assert!(parse(&serde_json::json!([])).is_err());
        assert!(defaults().len() > 35);
    }
}
