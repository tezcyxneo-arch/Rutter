# Rutter Durum (Asama Takibi)

Bu dosya, uzun gorev sirasinda baglam dolarsa kaldigimiz yeri kaybetmemek icin tutulur.
Calisma dizini: `C:\Users\Light\OneDrive\Desktop\Projeler\Rutter` (orijinal klasor), branch: `master`.

## Genel Kurallar / Durum
- Her asamadan sonra dur ve kullanici onayini bekle.
- Gecmisi yeniden yazma / force push YOK.
- Dogrulama: her asama sonunda `cargo test --locked` ve `cargo fmt --check` gecmeli.
- Bitince commitleri yalnizca etikete degil master dalina da push et; force push yapma.

## Asama 0 - Hazirlik ve hatalar (TAMAMLANDI)
- Loop-move fix, Str move + clone builtin, testler, temizlik commitleri mevcut (8f29dce, 639def6, b73e785).
- Dogrulama: `cargo test --locked` + `cargo fmt --check` gecti.

## Asama 1 - Rust tarzi sozdizimi (DEVAM EDIYOR / TAM DEGIL)
Hedef: `{}` bloklar, `;`, `//` yorum, `&& || !`, `else if`, match'te `=>`, `Enum::Variant`, `println!/print!`, `Vec<T>`, `String`, `<T>`. `requires/ensures` kalacak.

Tamamlananlar (bu tur):
- `println`/`println!` format string destegi: `println("{}", 1)` artik `1` basiyor (VM + native codegen). Test eklendi: `tests/cli.rs::println_format_placeholder_vm`.
- Lexer/parser tarafinda `{}`, `;`, `//`, `&& || !`, `else if`, `println!` zaten kabul ediliyor.

Eksik (Asama 1'i bitirmek icin):
- `examples/` dosyalari yeni sozdizimine cevrilecek (hello/fibonacci/loops cevrildi; digerleri kaldi).
- `libs/`, `Projects/`, `stdlib/` .rt dosyalari yeni sozdizimine cevrilecek.
- `tests/` icindeki gomulu Rutter kaynaklari eski sozdiziminde; yeni sozdizimine uyumlu hale getirilecek (cikti degismemeli).
- `README.md` ve dokuman ornekleri yeni sozdizimine guncellenecek.
- Tum `.rt` donusumu sonrasi `cargo test --locked` + `cargo fmt --check` dogrulanacak.

## Asama 2-15 (BASLAMADI)
- PROJE'deki sirayla.

## Bilinen Teknik Borc / Kisitlar
- `c_backend.rs` sadece scalar subset (Asama 11).
- `prove.rs` kisitli (Asama 14).
- Eski girinti/`:` sozdizimi parser'da hala kabul ediliyor (geriye uyum); kaynaklarin donusumu Asama 1 kapsaminda.
- Native build/link bu ortamda bazen junk `-o*.rcgu.o` artefakti birakiyor; silinince duzeliyor.
- Master, origin/main'den ayrismis (force push yok).
