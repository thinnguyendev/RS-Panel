//! What the module writes for Nginx: one file of `map` blocks for all websites
//! and the small files a website's own configuration points to.

use std::path::{Path, PathBuf};

use super::{Mode, Rules, Waf, MARK};
use crate::model::config::State;

/// Files nobody links to: secrets, repositories, dumps, and doors of software
/// that scanners try on every address. Matched against the decoded path.
const PROBE: &[&str] = &[
    r"/\.(env[a-z0-9_]*|git|gitignore|gitconfig|gitlab-ci|svn|hg|bzr|aws|azure|ssh|docker|dockercfg|kube|npmrc|pypirc|netrc|pgpass|my\.cnf|ds_store|htaccess|htpasswd|bash_history|bashrc|zsh_history|mysql_history|idea|vscode|travis|terraform|config|credentials|secrets?)([^a-z0-9]|$)",
    r"\.(sql|sqlite3?|bak|old|orig|save|swp|swo|mdb|pem|ppk|p12|pfx|jks|kdbx)(\.(gz|bz2|xz|zip|7z))?$",
    r"/(backups?|dump|db|database|mysql|www|wwwroot|public_html|htdocs|website)[-_.0-9]*\.(zip|rar|7z|tar|tgz|gz|bz2|xz|tar\.(gz|bz2|xz))$",
    r"\.(php|ini|inc|ya?ml|json|conf|env)(~|[._-](bak|old|orig|save|txt|swp|dist|sample|copy|[0-9]+))$",
    r"/(id_(rsa|dsa|ecdsa|ed25519)(\.pub)?|(server|private|privkey)\.key)$",
    r"/(docker-compose[^/]*\.ya?ml|dockerfile|composer\.(json|lock)|web\.config|credentials\.(json|csv|ya?ml)|secrets?\.(json|ya?ml)|appsettings[^/]*\.json|sftp-config\.json|terraform\.tfstate|(php_?)?info\.php)$",
    r"/(vendor/phpunit|phpunit/|_ignition/|telescope/requests|boaform/|hnap1|actuator(/|$)|solr/admin|manager/html|cgi-bin/(luci|\.|bash|sh|php)|server-(status|info)$|\+cscoe\+|jmx-console|invoker/|eval-stdin)",
    r"/(c99|r57|wso[0-9]*|b374k|(web)?shell[0-9]*|alfa[a-z]*|cmd)\.php$",
    r"/wp-content/(uploads|cache)/.*\.ph(p[0-9]?|tml|ar)$",
];

/// Attacks in the address as it was sent, so still percent-encoded.
/// The body of a request is not read.
const INJECT: &[&str] = &[
    r"((\.|%2e|%252e){2}(/|%2f|%5c|%252f|%255c)){2}",
    r"(etc(/|%2f)+(passwd|shadow)|proc(/|%2f)+self|win\.ini|boot\.ini|%00)",
    r"union(\+|%20|%09|%0[ad]|/\*[^&]*\*/)+((all|distinct)(\+|%20|%09|%0[ad]|/\*[^&]*\*/)+)?(\(|%28)*select",
    r"(information_schema|(sleep|benchmark|pg_sleep|extractvalue|updatexml|load_file)(\(|%28)|waitfor(\+|%20)+delay|into(\+|%20)+(out|dump)file)",
    r"('|%27)(\+|%20)*(or|and)(\+|%20)+('|%27|\(|%28)*[0-9]",
    r"(<|%3c)(script|iframe|svg(/|\+|%20)|img[^&]*onerror)",
    r"(\$|%24)(\{|%7b)(jndi|env|sys|lower|upper|(:|%3a))",
    r"(php|phar|expect|data)(:|%3a)(//|%2f%2f)",
    r"(allow_url_include|auto_prepend_file|call_user_func_array|(base64_decode|shell_exec|passthru|eval|system)(\(|%28))",
    r"(;|%3b|\||%7c|`|%60)(\+|%20)*(wget|curl|bash|chmod|busybox|nc)(\+|%20)",
];

const SCANNER: &str = r"(sqlmap|nikto|nmap|masscan|zgrab|nuclei|wpscan|dirbuster|gobuster|ffuf|feroxbuster|acunetix|nessus|openvas|netsparker|w3af|havij|zmeu|morfeus|l9explore|l9tcpid|leakix|censys|shodan|expanse|internetmeasurement|internet-measurement|jndi:|\(\) *\{)";
const AI: &str = r"(gptbot|claudebot|anthropic-ai|claude-web|ccbot|bytespider|meta-externalagent|facebookbot|amazonbot|cohere-|diffbot|imagesiftbot|omgili|timpibot|ai2bot|img2dataset|pangubot)";
const AI_SEARCH: &str = r"(chatgpt-user|oai-searchbot|claude-user|claude-searchbot|perplexitybot|perplexity-user|duckassistbot|youbot|meta-externalfetcher|mistralai-user)";
const SEO: &str = r"(ahrefs|semrush|mj12bot|dotbot|blexbot|seranking|dataforseo|serpstat|seekport|barkrowler|megaindex|zoominfobot|rogerbot|linkpadbot|siteauditbot)";
const LIBRARY: &str = r"(^(curl|wget|python|aiohttp|httpx|go-http-client|java/|okhttp|axios|node|undici|libwww|lwp|ruby|php/|guzzle|apache-httpclient|httrack|scrapy)|headlesschrome|phantomjs|scrapy|colly|puppeteer|playwright)";


/// Path patterns that start with ~ are regular expressions.
fn path_rule(p: &str) -> String {
    if let Some(r) = p.strip_prefix('~') {
        let r = r.replace("\\\\", "\\\\\\\\");
        return match r.strip_prefix('^') {
            Some(r) => format!("[^/]*(?:{r})"),
            None => format!("[^/]*.*(?:{r})"),
        };
    }
    let (host, path) = p.split_at(p.find('/').unwrap_or(0));
    let host = if host.is_empty() { "[^/]*".into() } else { literal(&host.to_lowercase()) };
    format!("{host}{}$", path.split('*').map(literal).collect::<Vec<_>>().join(".*"))
}
fn literal(s: &str) -> String {
    s.chars().map(|c| if c.is_ascii_alphanumeric() || !c.is_ascii() || matches!(c, ' ' | '/' | '-' | '_') { c.to_string() } else { format!("\\{c}") }).collect()
}

/// The names of the rules that are on, in the order in which they name a request.
fn names(r: &Rules) -> String {
    [("custom", true), ("scanner", r.scanner), ("probe", r.probe), ("inject", r.inject), ("ai", r.ai), ("aisearch", r.ai_search), ("seo", r.seo), ("library", r.library), ("empty", r.empty)]
        .into_iter().filter(|(_, on)| *on).map(|(n, _)| format!("{n},")).collect()
}

/// Folder with one empty file per banned address or closed website. Nginx only
/// looks whether the file exists, so nothing has to be reloaded.
pub fn live_dir(state: &State) -> PathBuf {
    super::guard_dir(state).join("live")
}

pub const STATIC: &str = "css|js|mjs|map|png|jpe?g|gif|webp|avif|svg|ico|woff2?|ttf|otf|eot|mp4|webm|mp3";

/// `first` are the names Nginx knows a website by, where they differ from ours.
pub fn rules(w: &Waf, trusted: &[String], first: &[(String, String)]) -> String {
    let mut out = String::from("# Written by RS Panel (WAF). Changes here are overwritten.\n");
    let mut trusted: Vec<&String> = trusted.iter().collect();
    trusted.sort();
    trusted.dedup();
    out += "geo $rspanel_waf_trusted {\n    default 0;\n";
    for t in trusted {
        out += &format!("    {t} 1;\n");
    }
    out += "}\n";
    let mut map = |from: &str, to: &str, default: &str, lines: Vec<(String, String)>| {
        out += &format!("map {from} ${to} {{\n    default \"{default}\";\n");
        for (r, v) in lines {
            // Nginx does not try patterns on an empty value.
            let mark = if r.is_empty() { "" } else { "~" };
            out += &format!("    \"{mark}{r}\" \"{v}\";\n");
        }
        out += "}\n";
    };
    map("$server_name", "rspanel_waf_site", "$server_name", first.iter().map(|(n, s)| (format!("^{}$", literal(n)), s.clone())).collect());
    let own = |s: &str| format!("^{}\\|", literal(s));
    map("$rspanel_waf_site", "rspanel_waf_on", &names(&w.rules), w.sites.iter().filter_map(|(n, s)| Some((format!("^{}$", literal(n)), names(s.rules.as_ref()?)))).collect());

    // Lists: those for every website and those of one, told apart by its name.
    let lists = |pick: fn(&super::Lists) -> &Vec<String>, rule: fn(&str) -> String, flags: &str, value: &str| -> Vec<(String, String)> {
        let all = pick(&w.lists).iter().map(|l| ("^[^|]*\\|".to_string(), l));
        let one = w.sites.iter().flat_map(|(n, s)| pick(&s.lists).iter().map(move |l| (own(n), l)));
        all.chain(one).map(|(site, l)| (format!("{flags}{site}{}", rule(l)), value.to_string())).collect()
    };
    let address = "\"$rspanel_waf_site|$host$uri\"";
    // Crawlers may always read what they are allowed to do.
    let always = ["^[^|]*\\|[^/]*/robots\\.txt$", "^[^|]*\\|[^/]*/\\.well-known/acme-challenge/"].map(|r| (r.to_string(), "1".to_string()));
    map(address, "rspanel_waf_skip", "0", always.into_iter().chain(lists(|l| &l.skip, path_rule, "", "1")).collect());
    let mut hits = String::new();
    let custom = [
        ("\"$rspanel_waf_site|$http_user_agent\"", "rspanel_waf_c1", lists(|l| &l.agents, |a| format!(".*{}", literal(a)), "*", "custom,")),
        (address, "rspanel_waf_c2", lists(|l| &l.paths, path_rule, "", "custom,")),
    ];
    for (from, to, l) in custom {
        if !l.is_empty() {
            map(from, to, "", l);
            hits += &format!("${to}");
        }
    }
    let on = |f: fn(&Rules) -> bool| f(&w.rules) || w.sites.values().any(|s| s.rules.as_ref().is_some_and(f));
    let one = |r: &str| vec![format!("*{r}")];
    let many = |r: &[&str]| r.iter().map(|r| format!("*{r}")).collect::<Vec<_>>();
    let kinds = [
        ("scanner", "$http_user_agent", on(|r| r.scanner), one(SCANNER)),
        ("probe", "$uri", on(|r| r.probe), many(PROBE)),
        ("inject", "$request_uri", on(|r| r.inject), many(INJECT)),
        ("ai", "$http_user_agent", on(|r| r.ai), one(AI)),
        ("aisearch", "$http_user_agent", on(|r| r.ai_search), one(AI_SEARCH)),
        ("seo", "$http_user_agent", on(|r| r.seo), one(SEO)),
        ("library", "$http_user_agent", on(|r| r.library), one(LIBRARY)),
        ("empty", "$http_user_agent", on(|r| r.empty), vec![String::new(), "^-$".into()]),
    ];
    for (name, from, _, l) in kinds.into_iter().filter(|k| k.2) {
        map(from, &format!("rspanel_waf_{name}"), "", l.into_iter().map(|r| (r, format!("{name},"))).collect());
        hits += &format!("$rspanel_waf_{name}");
    }
    map(&format!("\"$rspanel_waf_trusted|$rspanel_waf_skip|$rspanel_waf_on|,{hits}\""), "rspanel_waf_rule", "", vec![
        ("\\|,$".into(), String::new()),
        ("^(1|0\\|1)".into(), String::new()),
        // The first rule this website uses that the request also matched.
        ("^0\\|0\\|(?:[^|]*?,)??(?<rspanel_waf_r>[a-z]+),[^|]*\\|[^|]*,\\k<rspanel_waf_r>,".into(), "$rspanel_waf_r".into()),
    ]);
    // Bans and closed websites do not count for trusted addresses and exceptions.
    map("\"$rspanel_waf_trusted$rspanel_waf_skip\"", "rspanel_waf_gate", "free", vec![("^00$".into(), "on".into())]);
    map("\"$rspanel_waf_gate$cookie_rspanel_check\"", "rspanel_waf_quiz", "free", vec![(format!("^on(?!{}$)", w.token), "on".into())]);
    map("$uri", "rspanel_waf_page", "1", vec![(format!("*\\.({STATIC})$"), String::new())]);
    for m in ["block", "watch"] {
        out += &format!("log_format rspanel_waf_{m} '$time_iso8601\\t$rspanel_waf_rule\\t{m}\\t$remote_addr\\t$rspanel_waf_site\\t$request_method\\t$request_uri\\t$http_user_agent';\n").replace("\\t", "\t");
    }
    out += "log_format rspanel_waf_traffic '$msec\\t$rspanel_waf_site\\t$remote_addr\\t$status\\t$upstream_status\\t$uri\\t$http_user_agent';\n".replace("\\t", "\t").as_str();
    out
}

const WAIT: &str = "<!doctype html><html lang=en><meta charset=utf-8><meta name=viewport content='width=device-width'><meta name=robots content=noindex><title>One moment</title><style>body{font:16px/1.5 system-ui,sans-serif;display:grid;place-content:center;min-height:90vh;margin:0;padding:16px;text-align:center;color-scheme:light dark}</style>";

/// The files a website's line points to. "quiet" is for server blocks without
/// a log of their own, where adding one would switch off the inherited log.
pub fn guards(state: &State, token: &str) -> Vec<(PathBuf, String)> {
    let (d, live) = (super::guard_dir(state), live_dir(state).display().to_string());
    let log = |m: &str| format!("access_log {} rspanel_waf_{m} if=$rspanel_waf_rule;\naccess_log {} rspanel_waf_traffic if=$rspanel_waf_page;\n", super::log_path(state).display(), super::traffic::log_path(state).display());
    let refuse = format!(
        "if ($rspanel_waf_rule) {{\n    return 403;\n}}\n\
         if (-f {live}/ban/$rspanel_waf_gate/$rspanel_waf_site/$remote_addr) {{\n    return 429;\n}}\n\
         if (-f {live}/closed/$rspanel_waf_gate/$rspanel_waf_site) {{\n    rewrite ^ /rspanel-waf-closed last;\n}}\n\
         if (-f {live}/check/$rspanel_waf_quiz/$rspanel_waf_site) {{\n    rewrite ^ /rspanel-waf-check last;\n}}\n\
         location = /rspanel-waf-closed {{\n    internal;\n    default_type text/html;\n    add_header Retry-After 300 always;\n    add_header Cache-Control no-store always;\n    return 503 \"{WAIT}<h1>Too many requests right now</h1><p>This website is closed for a few minutes. Please try again later.</p>\";\n}}\n\
         location = /rspanel-waf-check {{\n    internal;\n    default_type text/html;\n    add_header Retry-After 60 always;\n    add_header Cache-Control no-store always;\n    return 503 \"{WAIT}<h1>One moment</h1><p id=t>Checking your browser.</p><noscript><p>Please turn on JavaScript to continue.</p></noscript><script>document.cookie='rspanel_check='+['{}','{}'].reverse().join('')+';path=/;max-age=86400;samesite=lax';if(document.cookie.indexOf('rspanel_check=')<0)document.getElementById('t').textContent='Please allow cookies to continue.';else setTimeout(function(){{location.reload()}},700)</script>\";\n}}\n",
        &token[token.len() / 2..], &token[..token.len() / 2],
    );
    vec![
        (d.join("block.conf"), format!("{refuse}{}", log("block"))),
        (d.join("block-quiet.conf"), refuse),
        // The rule is decided here, before a rewrite can change the path.
        (d.join("watch.conf"), format!("if ($rspanel_waf_rule) {{\n    set $rspanel_waf_seen 1;\n}}\n{}", log("watch"))),
    ]
}

fn named(l: &str) -> bool {
    l.trim_start().starts_with("server_name ")
}

/// Every name Nginx may know the server blocks of this file by.
pub fn first_names(content: &str) -> impl Iterator<Item = &str> {
    content.lines().filter(|l| named(l)).filter_map(|l| l.trim_start().strip_prefix("server_name ")?.split_whitespace().next()).map(|n| n.trim_end_matches(';')).filter(|n| !n.is_empty() && !n.starts_with('~') && *n != "_")
}

pub fn insert(content: &str, mode: Mode, dir: &Path) -> String {
    let ours = content.contains("Managed by RSPanel");
    let lines: Vec<&str> = content.lines().filter(|l| !l.ends_with(MARK)).collect();
    let mut out = String::new();
    for (i, l) in lines.iter().enumerate() {
        out += l;
        out.push('\n');
        if mode == Mode::Off || !named(l) || !l.trim_end().ends_with(';') {
            continue;
        }
        let logged = ours || lines[i + 1..].iter().take_while(|l| !named(l)).any(|l| l.trim_start().starts_with("access_log "));
        let file = match (mode, logged) {
            (Mode::Block, true) => "block.conf",
            (Mode::Block, false) => "block-quiet.conf",
            (_, true) => "watch.conf",
            _ => continue,
        };
        out += &format!("{}include {}/{file};{MARK}\n", &l[..l.len() - l.trim_start().len()], dir.display());
    }
    out
}

/// Whether requests to this website can be counted: only with a log of its own.
pub fn counted(content: &str) -> bool {
    insert(content, Mode::Watch, Path::new("/")).contains("/watch.conf;")
}

#[cfg(test)]
mod tests {
    use super::super::{Lists, Rules, Site};
    use super::*;

    const HAND: &str = "server\n{\n    listen 80;\n    server_name a.test;\n    location / { return 200; }\n}\nserver {\n\tserver_name b.test x.test;\n\taccess_log /x.log;\n}\n";

    #[test]
    fn a_website_can_be_put_back_exactly() {
        let d = Path::new("/d/waf");
        let on = insert(HAND, Mode::Block, d);
        assert!(on.contains("    include /d/waf/block-quiet.conf; # rspanel-waf\n") && on.contains("\tinclude /d/waf/block.conf; # rspanel-waf\n"));
        assert_eq!(insert(&on, Mode::Block, d), on);
        // Without a log there is nothing to watch.
        assert_eq!(insert(&on, Mode::Watch, d).matches(MARK).count(), 1);
        assert_eq!(insert(&on, Mode::Off, d), HAND);
        assert_eq!(first_names(HAND).collect::<Vec<_>>(), ["a.test", "b.test"]);
        assert!(super::counted(HAND) && !super::counted("server {\n server_name q;\n}\n"));
    }

    #[test]
    fn patterns() {
        assert_eq!(path_rule("/a.b/*"), "[^/]*/a\\.b/.*$");
        assert_eq!(path_rule("X.test/a+"), "x\\.test/a\\+$");
        assert_eq!(path_rule("~^/x-[0-9]{5}$"), "[^/]*(?:/x-[0-9]{5}$)");
        assert_eq!(path_rule("~\\d$"), "[^/]*.*(?:\\d$)");
    }

    #[test]
    fn a_rule_only_one_website_uses_is_written_for_it() {
        let mut w = Waf { token: "t".repeat(32), ..Default::default() };
        w.rules.seo = false;
        assert!(!rules(&w, &[], &[]).contains("ahrefs"));
        w.sites.insert("a.test".into(), Site { mode: Mode::Block, rules: Some(Rules { seo: true, ..w.rules.clone() }), lists: Lists { paths: vec!["/x".into()], ..Default::default() }, ..Default::default() });
        let t = rules(&w, &[], &[("www.a.test".into(), "a.test".into())]);
        assert!(t.contains("ahrefs") && t.contains("\"~^a\\.test$\" \"custom,scanner,probe,inject,ai,seo,\"") && t.contains("\"~^a\\.test\\|[^/]*/x$\" \"custom,\"") && t.contains("\"~^www\\.a\\.test$\" \"a.test\""), "{t}");
    }
}
