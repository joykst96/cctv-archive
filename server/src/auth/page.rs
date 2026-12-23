//! 로그인 화면.

fn escape(s: &str) -> String {
    s.chars()
        .map(|c| match c {
            '&' => "&amp;".into(),
            '<' => "&lt;".into(),
            '>' => "&gt;".into(),
            '"' => "&quot;".into(),
            '\'' => "&#x27;".into(),
            c => c.to_string(),
        })
        .collect()
}

/// `web/login.html`을 빌드한 것. 채울 자리가 둘 있다.
const PAGE: &str = include_str!("../../../web/dist/login.html");

pub fn login(next: &str, error: Option<&str>) -> String {
    // 채운 값 안의 `{{…}}`를 다시 채우지 않도록 한 번에 가른다.
    let (head, rest) = PAGE.split_once("{{error}}").expect("web/login.html에 {{error}}가 없다");
    let (middle, tail) = rest.split_once("{{next}}").expect("web/login.html에 {{next}}가 없다");
    [head, &escape(error.unwrap_or_default()), middle, &escape(next), tail].concat()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn fills_the_page_once() {
        let html = login("/?a={{error}}&b=\"", Some("<b>{{next}}</b>"));
        assert!(html.contains(r#"value="/?a={{error}}&amp;b=&quot;""#), "{html}");
        assert!(html.contains("&lt;b&gt;{{next}}&lt;/b&gt;"), "{html}");
        assert!(!login("/", None).contains("{{"));
    }

    #[test]
    fn escape_covers_all_metachars() {
        assert_eq!(escape(r#"<>&"'"#), "&lt;&gt;&amp;&quot;&#x27;");
        assert_eq!(escape("/cam1/x"), "/cam1/x");
    }
}
