#![no_main]

use lesslands_server::config::Config;
use libfuzzer_sys::fuzz_target;

fuzz_target!(|data: &[u8]| {
    if let Ok(config) = Config::parse(data) {
        let rendered = config.render();
        let again = Config::parse(rendered.as_bytes()).expect("rendered config parses");
        assert_eq!(again, config);
    }
});
