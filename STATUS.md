# Rutter Durum (Aşama Takibi)

Güncelleme: 2026-03-26

## Aktif Kural
- Her aşama bitince: ilgili testler çalışır, STATUS.md güncellenir, commit atılır.
- Her aşamadan sonra kullanıcı onayı beklenir.
- Bitince commit yalnızca etikete değil master dalına da push edilir; force push yok.

## Aşama Durumu
- [x] Aşama 0: Zorunlu Düzeltmeler (Spec ve Çekirdek Tutarlılık) — **TAMAMLANDI** (2026-03-20)
- [x] Aşama 1: Rust Tarzı Sözdizimi — **TAMAMLANDI** (2026-03-26, çekirdek dönüşüm)
- [ ] Aşama 2: Tip Sistemi + Result/Option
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

## Doğrulama (bu tur)
- cargo test --locked ✅ (98 passed; 0 failed)
- cargo fmt --check ✅

## Sonraki Aşama
- Aşama 2: Tip Sistemi + Result/Option
