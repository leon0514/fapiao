//! 基于关键词的发票分类规则。

use crate::models::{
    CATEGORY_FLIGHT, CATEGORY_HOTEL, CATEGORY_OTHER, CATEGORY_TAXI, CATEGORY_TRAIN,
};

/// 关键词权重。权重越高，越能确定发票类型。
const RULES: &[(&str, &[(&str, i32)])] = &[
    (
        CATEGORY_FLIGHT,
        &[
            ("航空运输电子客票行程单", 8),
            ("航空运输电子客票", 7),
            ("航班号", 6),
            ("民航发展基金", 5),
            ("燃油附加费", 4),
            ("航空运输", 4),
            ("机票", 3),
        ],
    ),
    (
        CATEGORY_TRAIN,
        &[
            ("铁路电子客票", 8),
            ("中国铁路", 6),
            ("铁路客运", 5),
            ("车次", 5),
            ("火车票", 5),
            ("高铁", 4),
            ("二等座", 4),
            ("一等座", 4),
        ],
    ),
    (
        CATEGORY_HOTEL,
        &[
            ("住宿服务", 6),
            ("住宿费", 6),
            ("酒店", 5),
            ("宾馆", 5),
            ("客房", 4),
            ("房费", 4),
            ("旅馆", 4),
            ("民宿", 3),
        ],
    ),
    (
        CATEGORY_TAXI,
        &[
            ("网约车", 6),
            ("出租车", 6),
            ("出租汽车", 6),
            ("的士", 5),
            ("客运服务", 5),
            ("打车", 5),
            ("滴滴", 4),
            ("运输服务", 3),
            ("旅客运输服务", 3),
            ("用车", 4),
            ("行程单", 4),
        ],
    ),
];

/// 返回分类结果及命中的关键词。
pub fn classify(text: &str) -> (String, Vec<String>) {
    let normalized: String = text.chars().filter(|c| !c.is_whitespace()).collect();

    let mut best: Option<(String, i32, Vec<String>)> = None;

    for (category, keywords) in RULES {
        let mut score = 0;
        let mut hits = Vec::new();
        for (keyword, weight) in *keywords {
            let count = normalized.matches(keyword).count();
            if count > 0 {
                score += weight * count.min(3) as i32;
                hits.push((*keyword).to_string());
            }
        }
        if score == 0 {
            continue;
        }
        let replace = match &best {
            None => true,
            Some((best_category, best_score, _)) => {
                score > *best_score
                    || (score == *best_score && priority(category) < priority(best_category))
            }
        };
        if replace {
            best = Some((category.to_string(), score, hits));
        }
    }

    match best {
        Some((category, score, hits)) if score >= 3 => (category, hits),
        _ => (CATEGORY_OTHER.to_string(), Vec::new()),
    }
}

fn priority(category: &str) -> u8 {
    match category {
        CATEGORY_FLIGHT => 0,
        CATEGORY_TRAIN => 1,
        CATEGORY_HOTEL => 2,
        CATEGORY_TAXI => 3,
        _ => 4,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn classifies_hotel() {
        let (category, _) = classify("电子发票（普通发票） *住宿服务*住宿费 合肥某某酒店有限公司");
        assert_eq!(category, CATEGORY_HOTEL);
    }

    #[test]
    fn classifies_taxi() {
        let (category, _) = classify(
            "旅客运输服务 *运输服务*客运服务费 滴滴出行科技有限公司 网约车",
        );
        assert_eq!(category, CATEGORY_TAXI);
    }

    #[test]
    fn classifies_train() {
        let (category, _) =
            classify("电子发票（铁路电子客票） 车次 G3196 二等座 中国铁路祝您旅途愉快");
        assert_eq!(category, CATEGORY_TRAIN);
    }

    #[test]
    fn classifies_flight() {
        let (category, _) = classify("航空运输电子客票行程单 航班号 MU5137 民航发展基金");
        assert_eq!(category, CATEGORY_FLIGHT);
    }

    #[test]
    fn hotel_wins_over_generic_transport() {
        let (category, _) = classify("住宿服务 *住宿服务*住宿费 会务费 *运输服务*客运服务费");
        assert_eq!(category, CATEGORY_HOTEL);
    }

    #[test]
    fn unknown_is_other() {
        let (category, hits) = classify("办公用品 *文具*笔记本");
        assert_eq!(category, CATEGORY_OTHER);
        assert!(hits.is_empty());
    }
}
