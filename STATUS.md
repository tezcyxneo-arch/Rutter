# Rutter Durum (Aşama Takibi)

Güncelleme: 2026-12-27

## Aktif Kural
- Her aşama bitince: ilgili testler çalışır, STATUS.md güncellenir, commit atılır.
- Normalde her aşamadan sonra kullanıcı onayı beklenir; bu turda kullanıcı geniş kapsamlı otonom çalışma istedi.
- Bitince commit yalnızca etikete değil `master` dalına da push edilir; force push yok.

## Aşama Durumu
- [x] Aşama 0: Zorunlu Düzeltmeler (Spec ve Çekirdek Tutarlılık) — **TAMAMLANDI** (2026-03-20)
- [x] Aşama 1: Rust Tarzı Sözdizimi — **TAMAMLANDI** (2026-03-26, çekirdek dönüşüm)
- [x] Aşama 2: Tip Sistemi + Result/Option — **TAMAMLANDI** (kısa Option/Result kurucuları, bağlamdan tür çıkarımı, `?`, VM/native testleri)
- [ ] Aşama 3: Trait / Impl / Generic — **SÜRÜYOR** (mevcut trait/impl/generic altyapısı + bitwise/shift operatörleri, bileşik atamalar, yeni yerleşikler)
- [ ] Aşama 4: Modül / Crate / Paket Modeli — **KISMİ** (`use`/`mod`, std modüller, döngü tespiti; brace tarzı `fn main` içeren modüllerin yüklenmesi düzeltildi)
- [ ] Aşama 5: Unsafe / FFI / Düşük Seviye Kontrol
- [ ] Aşama 6: Tooling Olgunlaştırma
- [ ] Aşama 7: Ekosistem / Stdlib / Registry
- [ ] Aşama 8: self-hosting (AŞIRI ZOR) — ayrı major program

## Aşama 1 Notları
- Parser/lexer Rust tarzı sözdizimini (brace bloklar, `;`, `//`, `fn`/`let`/`match`/`=>`) ve uyumluluk için eski girinti sözdizimini kabul eder.
- `println("{}", x)` biçim yer tutucusu VM ve native backend'de düzeltildi.
- `examples/`, `libs/`, `Projects/`, `stdlib/` altındaki `.rt` dosyaları Rust tarzına dönüştürüldü.

## Aşama 2 Notları
- `Option.Some(x)`, `Option.None`, `Result.Ok(x)`, `Result.Err(x)` kısa kurucuları somut `Option[T]`/`Result[T, E]` enumlarına çözülür.
- Tür çıkarımı `let` anotasyonu, dönüş tipi, atama hedefi, fonksiyon/metot argümanları, struct/tuple/list/Box elemanları, koleksiyon yerleşikleri ve karşılaştırmanın diğer tarafından yapılır.
- Bağlamsız `Option.None` / `Result.Ok` / `Result.Err` anlaşılır derleme hatasıyla reddedilir.
- Pozitif örnek: `examples/option_result.rt`; testler: `option_result_implicit_constructors_*`.

## Bu Tur Yapılanlar (Aşama 3/4 + Ekosistem)
- Tam bitwise/kaydırma operatörleri: `|`, `^`, `&`, `<<`, `>>`; öncelik sırası `| ^ & << >>` şeklinde ayrıştırılır. Kaydırma miktarı `0..63` dışında çalışma zamanı hatasıdır.
- Bileşik atamalar: `%=`, `&=`, `|=`, `^=`, `<<=`, `>>=` (değişken, alan ve indeks hedeflerinde).
- Yeni yerleşikler: `map_values`, `map_clear`, `map_get_or`, `str_repeat`, `str_chars`.
- C backend runtime'ına `rtr_shl`/`rtr_shr` eklendi; JS backend bitwise sonuçlarını BigInt sınır kontrolünden geçirir.
- Modül yükleme: brace tarzı `fn main() { ... }` içeren modüllerin kapanış `}` satırı artık atılıyor; `use` ile içe aktarma çalışıyor.
- `libs/tux/`: yorumlanan AI model çalışma zamanı (TuxLang yığın makinesi, tokenizer, MLP demo modeli). `docs/TUX.md` ayrı dokümantasyon. Model derlenmeden Rutter VM üzerinde `tux_run` ile çalışır.
- `Projects/HelloWorld` ve `Projects/Snake` JS backend alt kümesine uygun, temiz Rust tarzına getirildi; `snake_step`/`can_turn` dışa aktarımları korundu.
- `libs/**/*.rt` biçimlendirmesi normalize edildi; `libs/README.md`, `README.md`, `docs/LANGUAGE.md`, `docs/TUX.md` güncellendi.
- `examples/bitwise.rt` eklendi; pozitif/negatif testler `tests/cli.rs` içinde.

## Bu Tur Yapılanlar (rustc'siz derleme + Rut 1.1)
- `rutter build` artık `rustc` veya başka bir derleyici çağırmıyor; çalışan Rutter VM ikilisinin sonuna sıkıştırılmamış ikili bytecode paketi (`src/bundle.rs`, `RTRBNDL1` footer) eklenerek tek dosyalık çalıştırılabilir üretiliyor. Başlangıçta paket algılanıp bytecode doğrudan VM'de çalıştırılıyor; kaynak dosya silinse de çalışır.
- Eski Rust kod üreteci (`src/native.rs`) kaldırıldı; yerine paketleme, çıktı varsayılanları, üzerine yazma denetimi ve `Cached:` damga önbelleği getirildi.
- `build-lib` için C backend'e skaler dışa aktarım (`rutter_<ad>`) ve MSVC otomatik keşfi (`vswhere`/`vcvars64.bat`, `RUTTER_VCVARS`) eklendi. `build-c` aynı C derleyici keşfini kullanıyor.
- VM'e dış fonksiyon çağrıları eklendi (`src/ffi.rs`): C ABI için Windows `LoadLibraryW`/`GetProcAddress` (Unix `dlopen`/`dlsym`), `python:` köprüsü alt süreçle. `rutter run` extern çağrıları da artık rustc'siz doğrudan VM'de çalışıyor.
- `rut` 1.1.0'a güncellendi: `build-lib`/`build-js` yardımı, checksum/HMAC imza destekli paket API'si kök `src/rut_api.rs` ile eşitlendi, rustc'siz `rut build`, README/CHANGELOG güncellendi.
- Dokümantasyon: `README.md`, `docs/LANGUAGE.md`, `docs/PRODUCTION_GOALS.md`, `docs/REPO_SEPARATION.md` yeni paketli derleme modelini anlatıyor.
- Yeni test: `build_bundles_standalone_executable_without_rustc` (geçersiz `RUSTC`/`CC` ile derleme, paket işareti, üzerine yazma hatası, kaynak silindikten sonra çalıştırma).

## Doğrulama (bu tur)
- `cargo test --locked` — 108 CLI + birim/C backend testleri, **0 başarısız** (`all_library_ports_check_and_run` 167 `.rt` dosyasını kapsar).
- `cargo fmt --check` (kök ve `rut/`) — temiz.
- `cargo build --release --locked` (kök ve `rut/`) — başarılı.
- `cd rut && cargo test --locked` — 8 CLI testi geçti.
- `rutter build benchmarks/sum.rt` — `rustc`/`CC` olmadan ~15 ms; paketli exe sıcak çalışma ~13 ms, çıktı `666452314`.
- `rutter run benchmarks/sum.rt` — çıktı `666452314`, sıcak ~15 ms (release VM).
- `cargo build --release --locked` sonrası `build-lib`/FFI testleri (`shared_library_builds`, `external_c_abi_function`, `c_string_transfer`) geçti.
- Git: `master` ve `main` aynı commit'te; bu turda force push yapılmadı.

## Sonraki Aşama
- Aşama 3: trait/impl uyumluluk denetimlerinin ve generic kısıtlarının derinleştirilmesi.
- Aşama 4: modül nitelikli isimler (`mod::fn`) ve paket kayıt defteri genişletmesi.
