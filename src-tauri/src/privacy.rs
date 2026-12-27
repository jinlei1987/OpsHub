pub(crate) fn safe_text(s: &str) -> bool {
    let lower = s.to_lowercase();
    ![
        "pass",
        "secret",
        "credential",
        "apikey",
        "api_key",
        "privatekey",
        "private_key",
        "auth",
        "密文",
        "token",
        "密钥",
        "密码",
        "身份证",
        "手机",
        "****",
    ]
    .iter()
    .any(|v| lower.contains(v))
        && !s
            .split(|c: char| !c.is_ascii_digit())
            .any(|v| v.len() >= 11)
        && !s.contains('\0')
}
