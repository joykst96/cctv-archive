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

pub fn login(next: &str, error: Option<&str>) -> String {
    let next = escape(next);
    let err = error.map(|e| format!(r#"<p class="err" role="alert">{}</p>"#, escape(e))).unwrap_or_default();
    format!(
        r##"<!doctype html><html lang="ko"><meta charset="utf-8">
<meta name="viewport" content="width=device-width, initial-scale=1">
<title>로그인 — CCTV 아카이브</title>
<link rel="stylesheet" href="/tokens.css"><link rel="stylesheet" href="/components.css">
<style>
  *,*::before,*::after{{box-sizing:border-box}}
  body{{margin:0;min-height:100dvh;display:grid;place-items:center;
       background:var(--bg);color:var(--text);font:var(--font-sans);padding:var(--space-16)}}
  form{{width:100%;max-width:22rem;display:grid;gap:var(--space-12)}}
  h1{{margin:0 0 var(--space-8);font-size:var(--fs-title)}}
  .input{{width:100%;height:2.75rem}}
  .btn{{width:100%;height:2.75rem;justify-content:center}}
  .err{{margin:0;color:var(--err);font-size:var(--fs-body)}}
</style>
<form method="post" action="/login">
  <h1>CCTV 아카이브</h1>
  {err}
  <input type="hidden" name="next" value="{next}">
  <label class="field">
    <span class="label">비밀번호</span>
    <input class="input" type="password" name="password" autocomplete="current-password" autofocus required>
  </label>
  <button class="btn btn-accent" type="submit">로그인</button>
</form>
"##
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn escape_covers_all_metachars() {
        assert_eq!(escape(r#"<>&"'"#), "&lt;&gt;&amp;&quot;&#x27;");
        assert_eq!(escape("/cam1/x"), "/cam1/x");
    }
}
