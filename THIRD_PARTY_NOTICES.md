# Third-party notices

OpenTrading is licensed under the Apache License 2.0 (see `LICENSE`). Some files adapt code
from the projects below; their licenses apply to those portions.

The program is built with the Rust crates listed [at the end](#rust-crates), each under its own license.

## opencode

- Source: https://github.com/anomalyco/opencode (studied at commit `830d5eb5`)
- License: MIT

| OpenTrading file | Adapted from opencode |
| --- | --- |
| `crates/ot-llm/src/tokens.rs` (patterns of a request that is too long) | `packages/llm/src/provider-error.ts` |
| `crates/ot-tui/src/ui/editor.rs` (display-width counting) | `packages/tui/src/prompt/display.ts` |
| `crates/ot-tui/src/clipboard.rs` (OSC 52 + platform clipboard commands) | `packages/tui/src/clipboard.ts` |
| `crates/ot-tui/src/clipboard.rs` (reading a pasted image from the clipboard) | `packages/tui/src/clipboard.ts` |

```
MIT License

Copyright (c) 2025 opencode

Permission is hereby granted, free of charge, to any person obtaining a copy
of this software and associated documentation files (the "Software"), to deal
in the Software without restriction, including without limitation the rights
to use, copy, modify, merge, publish, distribute, sublicense, and/or sell
copies of the Software, and to permit persons to whom the Software is
furnished to do so, subject to the following conditions:

The above copyright notice and this permission notice shall be included in all
copies or substantial portions of the Software.

THE SOFTWARE IS PROVIDED "AS IS", WITHOUT WARRANTY OF ANY KIND, EXPRESS OR
IMPLIED, INCLUDING BUT NOT LIMITED TO THE WARRANTIES OF MERCHANTABILITY,
FITNESS FOR A PARTICULAR PURPOSE AND NONINFRINGEMENT. IN NO EVENT SHALL THE
AUTHORS OR COPYRIGHT HOLDERS BE LIABLE FOR ANY CLAIM, DAMAGES OR OTHER
LIABILITY, WHETHER IN AN ACTION OF CONTRACT, TORT OR OTHERWISE, ARISING FROM,
OUT OF OR IN CONNECTION WITH THE SOFTWARE OR THE USE OR OTHER DEALINGS IN THE
SOFTWARE.
```

## Rust crates

What the program links on Linux, Windows and macOS, from `Cargo.lock`. SQLite, built into it, is in the public domain.

| Crate | License | Source |
| --- | --- | --- |
| adler2 2.0.1 | 0BSD OR MIT OR Apache-2.0 | https://github.com/oyvindln/adler2 |
| adobe-cmap-parser 0.4.1 | MIT | https://github.com/jrmuizel/adobe-cmap-parser |
| aes 0.8.4 | MIT OR Apache-2.0 | https://github.com/RustCrypto/block-ciphers |
| aho-corasick 1.1.5 | Unlicense OR MIT | https://github.com/BurntSushi/aho-corasick |
| allocator-api2 0.2.22 | MIT OR Apache-2.0 | https://github.com/zakarumych/allocator-api2 |
| approx 0.5.1 | Apache-2.0 | https://github.com/brendanzab/approx |
| async-compression 0.4.55 | MIT OR Apache-2.0 | https://github.com/Nullus157/async-compression |
| async-trait 0.1.92 | MIT OR Apache-2.0 | https://github.com/dtolnay/async-trait |
| atomic-waker 1.1.2 | Apache-2.0 OR MIT | https://github.com/smol-rs/atomic-waker |
| base64 0.22.1 | MIT OR Apache-2.0 | https://github.com/marshallpierce/rust-base64 |
| base64 0.23.1 | MIT OR Apache-2.0 | https://github.com/marshallpierce/rust-base64 |
| bincode 1.3.3 | MIT | https://github.com/servo/bincode |
| bit-set 0.11.1 | Apache-2.0 OR MIT | https://github.com/contain-rs/bit-vec |
| bit-set 0.8.0 | Apache-2.0 OR MIT | https://github.com/contain-rs/bit-set |
| bit-vec 0.10.2 | Apache-2.0 OR MIT | https://github.com/contain-rs/bit-vec |
| bit-vec 0.8.0 | Apache-2.0 OR MIT | https://github.com/contain-rs/bit-vec |
| bitflags 2.13.2 | MIT OR Apache-2.0 | https://github.com/bitflags/bitflags |
| block-buffer 0.10.4 | MIT OR Apache-2.0 | https://github.com/RustCrypto/utils |
| block-padding 0.3.3 | MIT OR Apache-2.0 | https://github.com/RustCrypto/utils |
| bstr 1.14.0 | MIT OR Apache-2.0 | https://github.com/BurntSushi/bstr |
| bumpalo 3.20.4 | MIT OR Apache-2.0 | https://github.com/fitzgen/bumpalo |
| by_address 1.2.1 | MIT OR Apache-2.0 | https://github.com/mbrubeck/by_address |
| bytecount 0.6.9 | Apache-2.0/MIT | https://github.com/llogiq/bytecount |
| bytes 1.12.2 | MIT | https://github.com/tokio-rs/bytes |
| castaway 0.2.4 | MIT | https://github.com/sagebind/castaway |
| cbc 0.1.2 | MIT OR Apache-2.0 | https://github.com/RustCrypto/block-modes |
| cff-parser 0.1.0 | MIT OR Apache-2.0 | https://github.com/jrmuizel/cff-parser |
| cfg-if 1.0.5 | MIT OR Apache-2.0 | https://github.com/rust-lang/cfg-if |
| chacha20 0.10.2 | MIT OR Apache-2.0 | https://github.com/RustCrypto/stream-ciphers |
| cipher 0.4.4 | MIT OR Apache-2.0 | https://github.com/RustCrypto/traits |
| compact_str 0.9.1 | MIT | https://github.com/ParkMyCar/compact_str |
| compression-codecs 0.4.50 | MIT OR Apache-2.0 | https://github.com/Nullus157/async-compression |
| compression-core 0.4.34 | MIT OR Apache-2.0 | https://github.com/Nullus157/async-compression |
| constant_time_eq 0.6.2 | CC0-1.0 OR MIT-0 OR Apache-2.0 | https://codeberg.org/cesarb/constant_time_eq |
| convert_case 0.10.0 | MIT | https://github.com/rutrum/convert-case |
| core-foundation 0.10.1 | MIT OR Apache-2.0 | https://github.com/servo/core-foundation-rs |
| core-foundation-sys 0.8.7 | MIT OR Apache-2.0 | https://github.com/servo/core-foundation-rs |
| core_detect 1.0.0 | MIT/Apache-2.0 | https://github.com/thomcc/core_detect |
| cpufeatures 0.2.17 | MIT OR Apache-2.0 | https://github.com/RustCrypto/utils |
| cpufeatures 0.3.2 | MIT OR Apache-2.0 | https://github.com/RustCrypto/utils |
| crc32fast 1.5.6 | MIT OR Apache-2.0 | https://github.com/srijs/rust-crc32fast |
| crossterm 0.29.0 | MIT | https://github.com/crossterm-rs/crossterm |
| crossterm_winapi 0.9.1 | MIT | https://github.com/crossterm-rs/crossterm-winapi |
| crypto-common 0.1.7 | MIT OR Apache-2.0 | https://github.com/RustCrypto/traits |
| cssparser 0.38.0 | MPL-2.0 | https://github.com/servo/rust-cssparser |
| cssparser-macros 0.7.1 | MPL-2.0 | https://github.com/servo/rust-cssparser |
| deranged 0.5.9 | MIT OR Apache-2.0 | https://github.com/jhpratt/deranged |
| derive_more 2.1.1 | MIT | https://github.com/JelteF/derive_more |
| derive_more-impl 2.1.1 | MIT | https://github.com/JelteF/derive_more |
| digest 0.10.7 | MIT OR Apache-2.0 | https://github.com/RustCrypto/traits |
| displaydoc 0.2.7 | MIT OR Apache-2.0 | https://github.com/yaahc/displaydoc |
| document-features 0.2.12 | MIT OR Apache-2.0 | https://github.com/slint-ui/document-features |
| dom_query 0.30.1 | MIT | https://github.com/niklak/dom_query |
| dom_smoothie 0.20.0 | MIT | https://github.com/niklak/dom_smoothie |
| dtoa 1.0.11 | MIT OR Apache-2.0 | https://github.com/dtolnay/dtoa |
| dtoa-short 0.3.5 | MPL-2.0 | https://github.com/upsuper/dtoa-short |
| dunce 1.0.5 | CC0-1.0 OR MIT-0 OR Apache-2.0 | https://gitlab.com/kornelski/dunce |
| ecb 0.1.2 | MIT | https://github.com/magic-akari/ecb |
| either 1.19.0 | MIT OR Apache-2.0 | https://github.com/rayon-rs/either |
| encoding_rs 0.8.44 | (Apache-2.0 OR MIT) AND BSD-3-Clause | https://github.com/hsivonen/encoding_rs |
| equivalent 1.0.3 | Apache-2.0 OR MIT | https://github.com/indexmap-rs/equivalent |
| errno 0.3.15 | MIT OR Apache-2.0 | https://github.com/lambda-fairy/rust-errno |
| euclid 0.20.14 | MIT / Apache-2.0 | https://github.com/servo/euclid |
| fallible-iterator 0.3.0 | MIT/Apache-2.0 | https://github.com/sfackler/rust-fallible-iterator |
| fallible-streaming-iterator 0.1.9 | MIT/Apache-2.0 | https://github.com/sfackler/fallible-streaming-iterator |
| fancy-regex 0.16.2 | MIT | https://github.com/fancy-regex/fancy-regex |
| fastrand 2.5.0 | Apache-2.0 OR MIT | https://github.com/smol-rs/fastrand |
| flagset 0.4.7 | Apache-2.0 | https://github.com/enarx/flagset |
| flate2 1.1.11 | MIT OR Apache-2.0 | https://github.com/rust-lang/flate2-rs |
| fnv 1.0.7 | Apache-2.0 / MIT | https://github.com/servo/rust-fnv |
| foldhash 0.1.5 | Zlib | https://github.com/orlp/foldhash |
| foldhash 0.2.0 | Zlib | https://github.com/orlp/foldhash |
| form_urlencoded 1.2.3 | MIT OR Apache-2.0 | https://github.com/servo/rust-url |
| futures 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-channel 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-core 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-executor 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-io 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-macro 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-sink 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-task 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| futures-util 0.3.34 | MIT OR Apache-2.0 | https://github.com/rust-lang/futures-rs |
| generic-array 0.14.7 | MIT | https://github.com/fizyk20/generic-array.git |
| getrandom 0.2.17 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom |
| getrandom 0.3.4 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom |
| getrandom 0.4.4 | MIT OR Apache-2.0 | https://github.com/rust-random/getrandom |
| gjson 0.8.1 | MIT | https://github.com/tidwall/gjson.rs |
| globset 0.4.22 | Unlicense OR MIT | https://github.com/BurntSushi/ripgrep/tree/master/crates/globset |
| h2 0.4.21 | MIT | https://github.com/hyperium/h2 |
| hashbrown 0.15.5 | MIT OR Apache-2.0 | https://github.com/rust-lang/hashbrown |
| hashbrown 0.17.2 | MIT OR Apache-2.0 | https://github.com/rust-lang/hashbrown |
| hashlink 0.10.0 | MIT OR Apache-2.0 | https://github.com/kyren/hashlink |
| heck 0.5.0 | MIT OR Apache-2.0 | https://github.com/withoutboats/heck |
| html-escape 0.2.15 | MIT | https://github.com/magiclen/html-escape |
| html5ever 0.40.1 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| http 1.6.0 | MIT OR Apache-2.0 | https://github.com/hyperium/http |
| http-body 1.1.0 | MIT | https://github.com/hyperium/http-body |
| http-body-util 0.1.5 | MIT | https://github.com/hyperium/http-body |
| httparse 1.10.1 | MIT OR Apache-2.0 | https://github.com/seanmonstar/httparse |
| httpdate 1.0.4 | MIT OR Apache-2.0 | https://github.com/pyfisch/httpdate |
| hyper 1.13.1 | MIT | https://github.com/hyperium/hyper |
| hyper-rustls 0.27.11 | Apache-2.0 OR ISC OR MIT | https://github.com/rustls/hyper-rustls |
| hyper-util 0.1.22 | MIT | https://github.com/hyperium/hyper-util |
| icu_collator 2.4.1 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_collator_data 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_collections 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_locale_core 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_locale_fallback 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_locale_fallback_data 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_normalizer 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_normalizer_data 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_properties 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_properties_data 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| icu_provider 2.4.0 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| idna 1.1.0 | MIT OR Apache-2.0 | https://github.com/servo/rust-url/ |
| idna_adapter 1.2.2 | Apache-2.0 OR MIT | https://github.com/hsivonen/idna_adapter |
| include_dir 0.7.4 | MIT | https://github.com/Michael-F-Bryan/include_dir |
| include_dir_macros 0.7.4 | MIT | https://github.com/Michael-F-Bryan/include_dir |
| indexmap 2.15.0 | Apache-2.0 OR MIT | https://github.com/indexmap-rs/indexmap |
| inout 0.1.4 | MIT OR Apache-2.0 | https://github.com/RustCrypto/utils |
| ipnet 2.12.3 | MIT OR Apache-2.0 | https://github.com/krisprice/ipnet |
| itertools 0.14.0 | MIT OR Apache-2.0 | https://github.com/rust-itertools/itertools |
| itoa 1.0.19 | MIT OR Apache-2.0 | https://github.com/dtolnay/itoa |
| jiff 0.2.46 | Unlicense OR MIT | https://github.com/BurntSushi/jiff |
| jiff-core 0.1.8 | Unlicense OR MIT | https://github.com/BurntSushi/jiff |
| jiff-static 0.2.46 | Unlicense OR MIT | https://github.com/BurntSushi/jiff |
| jiff-tzdb 0.1.10 | Unlicense OR MIT | https://github.com/BurntSushi/jiff |
| jiff-tzdb-platform 0.1.3 | Unlicense OR MIT | https://github.com/BurntSushi/jiff |
| kasuari 0.4.15 | MIT OR Apache-2.0 | https://github.com/ratatui/kasuari |
| libc 0.2.192 | MIT OR Apache-2.0 | https://github.com/rust-lang/libc |
| libm 0.2.16 | MIT | https://github.com/rust-lang/compiler-builtins |
| libsqlite3-sys 0.35.0 | MIT | https://github.com/rusqlite/rusqlite |
| linked-hash-map 0.5.6 | MIT/Apache-2.0 | https://github.com/contain-rs/linked-hash-map |
| linux-raw-sys 0.12.1 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | https://github.com/sunfishcode/linux-raw-sys |
| litemap 0.8.3 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| litrs 1.1.0 | MIT OR Apache-2.0 | https://github.com/LukasKalbertodt/litrs |
| lock_api 0.4.14 | MIT OR Apache-2.0 | https://github.com/Amanieu/parking_lot |
| log 0.4.35 | MIT OR Apache-2.0 | https://github.com/rust-lang/log |
| lopdf 0.36.0 | MIT | https://github.com/J-F-Liu/lopdf.git |
| lru 0.18.5 | MIT | https://github.com/jeromefroe/lru-rs.git |
| lru-slab 0.1.3 | MIT OR Apache-2.0 OR Zlib | https://github.com/Ralith/lru-slab |
| markup5ever 0.40.0 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| md-5 0.10.6 | MIT OR Apache-2.0 | https://github.com/RustCrypto/hashes |
| memchr 2.8.4 | Unlicense OR MIT | https://github.com/BurntSushi/memchr |
| mime 0.3.18 | MIT OR Apache-2.0 | https://github.com/hyperium/mime |
| miniz_oxide 0.9.1 | MIT OR Zlib OR Apache-2.0 | https://github.com/Frommi/miniz_oxide/tree/master/miniz_oxide |
| mio 1.2.6 | MIT | https://github.com/tokio-rs/mio |
| multiversion_no_op 1.0.0 | Apache-2.0 OR MIT | https://github.com/hsivonen/multiversion_no_op |
| new_debug_unreachable 1.0.6 | MIT | https://github.com/mbrubeck/rust-debug-unreachable |
| nix 0.32.0 | MIT | https://github.com/nix-rust/nix |
| nom 8.0.0 | MIT | https://github.com/rust-bakery/nom |
| nom_locate 5.0.0 | MIT | https://github.com/fflorent/nom_locate |
| num-conv 0.2.2 | MIT OR Apache-2.0 | https://github.com/jhpratt/num-conv |
| num-traits 0.2.19 | MIT OR Apache-2.0 | https://github.com/rust-num/num-traits |
| once_cell 1.21.4 | MIT OR Apache-2.0 | https://github.com/matklad/once_cell |
| openssl-probe 0.2.2 | MIT OR Apache-2.0 | https://github.com/rustls/openssl-probe |
| palette 0.7.7 | MIT OR Apache-2.0 | https://github.com/Ogeon/palette |
| palette_derive 0.7.7 | MIT OR Apache-2.0 | https://github.com/Ogeon/palette |
| palette_math 0.7.7 | MIT OR Apache-2.0 | https://github.com/Ogeon/palette |
| parking_lot 0.12.5 | MIT OR Apache-2.0 | https://github.com/Amanieu/parking_lot |
| parking_lot_core 0.9.12 | MIT OR Apache-2.0 | https://github.com/Amanieu/parking_lot |
| pdf-extract 0.9.0 | MIT | https://github.com/jrmuizel/pdf-extract |
| percent-encoding 2.3.2 | MIT OR Apache-2.0 | https://github.com/servo/rust-url/ |
| phf 0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| phf_generator 0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| phf_macros 0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| phf_shared 0.14.0 | MIT | https://github.com/rust-phf/rust-phf |
| pin-project-lite 0.2.19 | Apache-2.0 OR MIT | https://github.com/taiki-e/pin-project-lite |
| plist 1.11.0 | MIT | https://github.com/ebarnard/rust-plist/ |
| pom 1.1.0 | MIT | https://github.com/J-F-Liu/pom.git |
| portable-atomic 1.15.0 | Apache-2.0 OR MIT | https://github.com/taiki-e/portable-atomic |
| postscript 0.14.1 | Apache-2.0/MIT | https://github.com/bodoni/postscript |
| potential_utf 0.1.6 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| powerfmt 0.2.1 | MIT OR Apache-2.0 | https://github.com/jhpratt/powerfmt |
| ppv-lite86 0.2.21 | MIT OR Apache-2.0 | https://github.com/cryptocorrosion/cryptocorrosion |
| precomputed-hash 0.1.1 | MIT | https://github.com/emilio/precomputed-hash |
| proc-macro2 1.0.109 | MIT OR Apache-2.0 | https://github.com/dtolnay/proc-macro2 |
| pulldown-cmark 0.13.6 | MIT | https://github.com/raphlinus/pulldown-cmark |
| quick-xml 0.42.0 | MIT | https://github.com/tafia/quick-xml |
| quinn 0.11.12 | MIT OR Apache-2.0 | https://github.com/quinn-rs/quinn |
| quinn-proto 0.11.19 | MIT OR Apache-2.0 | https://github.com/quinn-rs/quinn |
| quinn-udp 0.5.16 | MIT OR Apache-2.0 | https://github.com/quinn-rs/quinn |
| quote 1.0.47 | MIT OR Apache-2.0 | https://github.com/dtolnay/quote |
| rand 0.10.5 | MIT OR Apache-2.0 | https://github.com/rust-random/rand |
| rand 0.9.5 | MIT OR Apache-2.0 | https://github.com/rust-random/rand |
| rand_chacha 0.9.0 | MIT OR Apache-2.0 | https://github.com/rust-random/rand |
| rand_core 0.10.1 | MIT OR Apache-2.0 | https://github.com/rust-random/rand_core |
| rand_core 0.9.5 | MIT OR Apache-2.0 | https://github.com/rust-random/rand |
| rand_pcg 0.10.3 | MIT OR Apache-2.0 | https://github.com/rust-random/rngs |
| rangemap 1.10.0 | MIT/Apache-2.0 | https://github.com/jeffparsons/rangemap |
| ratatui-core 0.1.2 | MIT | https://github.com/ratatui/ratatui |
| regex 1.13.2 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex |
| regex-automata 0.4.19 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex |
| regex-syntax 0.8.12 | MIT OR Apache-2.0 | https://github.com/rust-lang/regex |
| reqwest 0.12.28 | MIT OR Apache-2.0 | https://github.com/seanmonstar/reqwest |
| ring 0.17.14 | Apache-2.0 AND ISC | https://github.com/briansmith/ring |
| roxmltree 0.21.3 | MIT OR Apache-2.0 | https://github.com/RazrFalcon/roxmltree |
| rusqlite 0.37.0 | MIT | https://github.com/rusqlite/rusqlite |
| rustc-hash 2.1.5 | Apache-2.0 OR MIT | https://github.com/rust-lang/rustc-hash |
| rustix 1.1.7 | Apache-2.0 WITH LLVM-exception OR Apache-2.0 OR MIT | https://github.com/bytecodealliance/rustix |
| rustls 0.23.49 | Apache-2.0 OR ISC OR MIT | https://github.com/rustls/rustls |
| rustls-native-certs 0.8.5 | Apache-2.0 OR ISC OR MIT | https://github.com/rustls/rustls-native-certs |
| rustls-pki-types 1.16.0 | MIT OR Apache-2.0 | https://github.com/rustls/pki-types |
| rustls-webpki 0.103.17 | ISC | https://github.com/rustls/webpki |
| rustversion 1.0.23 | MIT OR Apache-2.0 | https://github.com/dtolnay/rustversion |
| ryu 1.0.23 | Apache-2.0 OR BSL-1.0 | https://github.com/dtolnay/ryu |
| ryu-js 1.0.4 | Apache-2.0 OR BSL-1.0 | https://github.com/boa-dev/ryu-js |
| same-file 1.0.6 | Unlicense/MIT | https://github.com/BurntSushi/same-file |
| schannel 0.1.31 | MIT | https://github.com/steffengy/schannel-rs |
| scopeguard 1.2.0 | MIT OR Apache-2.0 | https://github.com/bluss/scopeguard |
| security-framework 3.7.0 | MIT OR Apache-2.0 | https://github.com/kornelski/rust-security-framework |
| security-framework-sys 2.17.0 | MIT OR Apache-2.0 | https://github.com/kornelski/rust-security-framework |
| selectors 0.41.0 | MPL-2.0 | https://github.com/servo/stylo |
| serde 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_core 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_derive 1.0.230 | MIT OR Apache-2.0 | https://github.com/serde-rs/serde |
| serde_json 1.0.157 | MIT OR Apache-2.0 | https://github.com/serde-rs/json |
| serde_urlencoded 0.7.1 | MIT/Apache-2.0 | https://github.com/nox/serde_urlencoded |
| serde_yaml_ng 0.10.0 | MIT | https://github.com/acatton/serde-yaml-ng |
| servo_arc 0.5.0 | MIT OR Apache-2.0 | https://github.com/servo/stylo |
| sha1 0.10.7 | MIT OR Apache-2.0 | https://github.com/RustCrypto/hashes |
| sha2 0.10.9 | MIT OR Apache-2.0 | https://github.com/RustCrypto/hashes |
| signal-hook 0.3.18 | Apache-2.0/MIT | https://github.com/vorner/signal-hook |
| signal-hook-mio 0.2.5 | MIT OR Apache-2.0 | https://github.com/vorner/signal-hook |
| signal-hook-registry 1.4.9 | MIT OR Apache-2.0 | https://github.com/vorner/signal-hook |
| simd-adler32 0.3.10 | MIT | https://github.com/mcountryman/simd-adler32 |
| simdutf8 0.1.5 | MIT OR Apache-2.0 | https://github.com/rusticstuff/simdutf8 |
| siphasher 1.0.6 | MIT OR Apache-2.0 | https://github.com/jedisct1/rust-siphash |
| slab 0.4.12 | MIT | https://github.com/tokio-rs/slab |
| smallvec 1.16.7 | MIT OR Apache-2.0 | https://github.com/smallvec/smallvec |
| socket2 0.6.7 | MIT OR Apache-2.0 | https://github.com/rust-lang/socket2 |
| stable_deref_trait 1.2.1 | MIT OR Apache-2.0 | https://github.com/storyyeller/stable_deref_trait |
| static_assertions 1.1.0 | MIT OR Apache-2.0 | https://github.com/nvzqz/static-assertions-rs |
| string_cache 0.11.0 | MIT OR Apache-2.0 | https://github.com/servo/string-cache |
| stringprep 0.1.5 | MIT/Apache-2.0 | https://github.com/sfackler/rust-stringprep |
| strum 0.28.0 | MIT | https://github.com/Peternator7/strum |
| strum_macros 0.28.0 | MIT | https://github.com/Peternator7/strum |
| subtle 2.6.1 | BSD-3-Clause | https://github.com/dalek-cryptography/subtle |
| syn 2.0.119 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| syn 3.0.10 | MIT OR Apache-2.0 | https://github.com/dtolnay/syn |
| sync_wrapper 1.0.3 | Apache-2.0 | https://github.com/Actyx/sync_wrapper |
| synstructure 0.14.0 | MIT | https://github.com/mystor/synstructure |
| syntect 5.3.0 | MIT | https://github.com/trishume/syntect |
| tendril 0.5.1 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| thiserror 2.0.24 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| thiserror-impl 2.0.24 | MIT OR Apache-2.0 | https://github.com/dtolnay/thiserror |
| time 0.3.55 | MIT OR Apache-2.0 | https://github.com/time-rs/time |
| time-core 0.1.9 | MIT OR Apache-2.0 | https://github.com/time-rs/time |
| time-macros 0.2.32 | MIT OR Apache-2.0 | https://github.com/time-rs/time |
| tinystr 0.8.5 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| tinyvec 1.13.3 | Zlib OR Apache-2.0 OR MIT | https://github.com/Lokathor/tinyvec |
| tokio 1.55.0 | MIT | https://github.com/tokio-rs/tokio |
| tokio-macros 2.7.2 | MIT | https://github.com/tokio-rs/tokio |
| tokio-rustls 0.26.6 | MIT OR Apache-2.0 | https://github.com/rustls/tokio-rustls |
| tokio-util 0.7.20 | MIT | https://github.com/tokio-rs/tokio |
| tower 0.5.3 | MIT | https://github.com/tower-rs/tower |
| tower-http 0.6.11 | MIT | https://github.com/tower-rs/tower-http |
| tower-layer 0.3.3 | MIT | https://github.com/tower-rs/tower |
| tower-service 0.3.3 | MIT | https://github.com/tower-rs/tower |
| tracing 0.1.45 | MIT | https://github.com/tokio-rs/tracing |
| tracing-core 0.1.37 | MIT | https://github.com/tokio-rs/tracing |
| try-lock 0.2.5 | MIT | https://github.com/seanmonstar/try-lock |
| type1-encoding-parser 0.1.1 | MIT | https://github.com/jrmuizel/type1-encoding-parser |
| typed-path 0.13.0 | MIT OR Apache-2.0 | https://github.com/chipsenkbeil/typed-path |
| typenum 1.20.1 | MIT OR Apache-2.0 | https://github.com/paholg/typenum |
| unicase 2.10.0 | MIT OR Apache-2.0 | https://github.com/seanmonstar/unicase |
| unicode-bidi 0.3.18 | MIT OR Apache-2.0 | https://github.com/servo/unicode-bidi |
| unicode-ident 1.0.27 | (MIT OR Apache-2.0) AND Unicode-3.0 | https://github.com/dtolnay/unicode-ident |
| unicode-normalization 0.1.26 | (MIT OR Apache-2.0) AND Unicode-3.0 | https://github.com/unicode-rs/unicode-normalization |
| unicode-properties 0.1.5 | (MIT OR Apache-2.0) AND Unicode-3.0 | https://github.com/unicode-rs/unicode-properties |
| unicode-segmentation 1.14.0 | MIT OR Apache-2.0 | https://github.com/unicode-rs/unicode-segmentation |
| unicode-truncate 2.0.1 | MIT OR Apache-2.0 | https://github.com/Aetf/unicode-truncate |
| unicode-width 0.2.3 | MIT OR Apache-2.0 | https://github.com/unicode-rs/unicode-width |
| unsafe-libyaml 0.2.11 | MIT | https://github.com/dtolnay/unsafe-libyaml |
| untrusted 0.9.0 | ISC | https://github.com/briansmith/untrusted |
| url 2.5.9 | MIT OR Apache-2.0 | https://github.com/servo/rust-url |
| utf16_iter 1.1.0 | Apache-2.0 OR MIT | https://github.com/hsivonen/utf16_iter |
| utf8_iter 1.1.0 | Apache-2.0 OR MIT | https://github.com/hsivonen/utf8_iter |
| utf_types 1.0.0 | Apache-2.0 OR MIT | https://github.com/hsivonen/utf_types |
| uuid 1.30.0 | Apache-2.0 OR MIT | https://github.com/uuid-rs/uuid |
| walkdir 2.5.1 | Unlicense/MIT | https://github.com/BurntSushi/walkdir |
| want 0.3.2 | MIT | https://github.com/seanmonstar/want |
| web_atoms 0.3.0 | MIT OR Apache-2.0 | https://github.com/servo/html5ever |
| webpki-roots 1.0.12 | CDLA-Permissive-2.0 | https://github.com/rustls/webpki-roots |
| weezl 0.1.12 | MIT OR Apache-2.0 | https://github.com/image-rs/weezl |
| winapi 0.3.9 | MIT/Apache-2.0 | https://github.com/retep998/winapi-rs |
| winapi-util 0.1.11 | Unlicense OR MIT | https://github.com/BurntSushi/winapi-util |
| windows-link 0.101.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-link 0.2.1 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-sys 0.101.0 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| windows-sys 0.61.2 | MIT OR Apache-2.0 | https://github.com/microsoft/windows-rs |
| write16 1.0.0 | Apache-2.0 OR MIT | https://github.com/hsivonen/write16 |
| writeable 0.6.4 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| yaml-rust 0.4.5 | MIT/Apache-2.0 | https://github.com/chyh1990/yaml-rust |
| yoke 0.8.4 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| yoke-derive 0.8.4 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerocopy 0.8.66 | BSD-2-Clause OR Apache-2.0 OR MIT | https://github.com/google/zerocopy |
| zerofrom 0.1.8 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerofrom-derive 0.1.8 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zeroize 1.9.2 | Apache-2.0 OR MIT | https://github.com/RustCrypto/utils |
| zeroize_derive 1.5.0 | Apache-2.0 OR MIT | https://github.com/RustCrypto/utils |
| zerotrie 0.2.5 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerovec 0.11.9 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zerovec-derive 0.11.7 | Unicode-3.0 | https://github.com/unicode-org/icu4x |
| zip 9.10.1 | MIT | https://github.com/zip-rs/zip2 |
| zlib-rs 0.6.10 | Zlib | https://github.com/trifectatechfoundation/zlib-rs |
| zmij 1.0.23 | MIT | https://github.com/dtolnay/zmij |
| zopfli 0.8.4 | Apache-2.0 | https://github.com/zopfli-rs/zopfli |
