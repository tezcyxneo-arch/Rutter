# Rutter Durum (Aşama Takibi)

Güncelleme: 2026-12-27

## Aktif Kural
- Her aşama bitince: ilgili testler çalışır, STATUS.md güncellenir, commit atılır.
- Her aşamadan sonra kullanıcı onayı beklenir.
- Bitince commit yalnızca etikete değil master dalına da push edilir; force push yok.

## Aşama Durumu
- [x] Aşama 0: Zorunlu Düzeltmeler (Spec ve Çekirdek Tutarlılık) — **TAMAMLANDI** (2026-03-20)
- [x] Aşama 1: Rust Tarzı Sözdizimi — **TAMAMLANDI** (2026-03-26, çekirdek dönüşüm)
- [ ] Aşama 2: Tip Sistemi + Result/Option — **KISMİ** (kısa Option/Result kurucuları ve bağlamdan tür çıkarımı tamamlandı)
- [ ] Aşama 3: Trait / Impl / Generic
- [ ] Aşama 4: Modül / Crate / Paket Modeli
- [ ] Aşama 5: Unsafe / FFI / Düşük Seviye Kontrol
- [ ] Aşama 6: Tooling Olgunlaştırma
- [ ] Aşama 7: Ekosistem / Stdlib / Registry
- [ ] Aşama 8: self-hosting (AŞIRI ZOR) — ayrı major program

## Aşama 1 Notları (dürüst)
- Parser/lexer yeni Rust-tarzı sözdizimini kabul ediyor (brace bloklar, ;, //, n/let/match/=> vb.). Eski sözdizimi de uyumluluk için kabul ediliyor (kırılma azaltma).
- println("{}" , x) VM/native format placeholder düzeltildi ({} artık değeri basar).
- examples/, libs/, Projects/, stdlib/ altındaki .rt dosyaları yeni sözdizimine dönüştürüldü (mekanik dönüşüm + doğrulama). Tüm bu dosyalar utter check geçiyor (stdlib modülleri main gerektirmediği için check dışı davranış aynı).
- 	ests/cli.rs ve diğer testlerdeki gömülü Rutter kaynakları henüz toplu dönüştürülmedi; derleyici eski sözdizimini de kabul ettiği için testler geçiyor. (Takip: Aşama 2+ sırasında kademeli temizlenebilir.)
- README/docs kısmen güncellendi; tam dil referansı Aşama 2-3 ile birlikte genişleyecek.

## Aşama 2 Notları (kısmi, 2026-12-27)
- `Option.Some(x)`, `Option.None`, `Result.Ok(x)` ve `Result.Err(x)` kısa kurucuları somut `Option[T]`/`Result[T, E]` enumlarına çözülüyor.
- Tür çıkarımı `let` tür anotasyonu, fonksiyon dönüş tipi, atama hedefi, fonksiyon/metot argümanları, struct/tuple/list/Box elemanları, koleksiyon builtin'leri ve eşitlik karşılaştırmasının diğer tarafından yapılıyor.
- `Option.Some(x)` payload türünden `Option[T]` çıkarır; bağlamsız `Option.None` / `Result.Ok` / `Result.Err` anlaşılır bir derleme hatasıyla reddedilir (codegen'e ham `Option`/`Result` kalmaz).
- Generic fonksiyon çağrılarında tür argümanı çıkarımı kısa kurucularla ve monomorfize edilmiş tiplerle uyumlu; explicit generic çağrılar da bağlam sağlar.
- Pozitif örnek: `examples/option_result.rt`; pozitif/negatif testler: `tests/cli.rs` (`option_result_implicit_constructors_*`). VM, native derleme ve `?` operatörü kapsandı.

## Doğrulama (bu tur)
- cargo test --locked ✅ (102 CLI + 14 unit + 2 C backend testi = 118 passed; 0 failed)
- cargo fmt --check ✅

## Sonraki Aşama
- Aşama 2: kalan tip sistemi işleri (Option/Result dışındaki eksikler) ve sonraki aşamalar
