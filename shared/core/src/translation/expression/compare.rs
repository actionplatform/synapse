use std::rc::Rc;

use crate::translation::json::Json;

pub fn number(value: &Json) -> f64 {
    if value.is_primitive() {
        value.number()
    } else {
        f64::NAN
    }
}

pub fn same(left: &Json, right: &Json) -> bool {
    match (left, right) {
        (Json::String(left), Json::String(right)) => left.to_lowercase() == right.to_lowercase(),
        (Json::Array(left), Json::Array(right)) => Rc::ptr_eq(left, right),
        (Json::Object(left), Json::Object(right)) => Rc::ptr_eq(left, right),
        _ => number(left) == number(right),
    }
}

pub fn compare(operator: &str, left: &Json, right: &Json) -> bool {
    match operator {
        "==" => return same(left, right),
        "!=" => return !same(left, right),
        _ => {}
    }

    if let (Json::String(left), Json::String(right)) = (left, right) {
        let order = crate::translation::text::code_units(&left.to_lowercase(), &right.to_lowercase());

        return match operator {
            "<" => order.is_lt(),
            ">" => order.is_gt(),
            "<=" => order.is_le(),
            _ => order.is_ge(),
        };
    }

    let (left, right) = (number(left), number(right));

    match operator {
        "<" => left < right,
        ">" => left > right,
        "<=" => left <= right,
        _ => left >= right,
    }
}
