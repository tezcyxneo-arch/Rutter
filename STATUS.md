# Rutter Durum (Aşama Takibi)

Bu dosya, uzun görev sırasında bağlam dolarsa kaldığımız yeri kaybetmemek için tutulur.
Çalışma dizini: `C:\Users\Light\OneDrive\Desktop\Projeler\Rutter` (orijinal klasör), branch: `master`.

## Genel Kurallar / Durum
- Kullanıcı talimatı: tüm aşamaları yap; onay bekleme; tehlikeli değişiklik/silmede normalde onay istenir ama kullanıcı "onay bekleme" dedi.
- PROJE kuralı: geçmişi yeniden yazma / force push YOK (ön görev zaten yapıldı ve pushlandı). Bundan sonra yapılmayacak.
- Doğrulama: her aşama sonunda `cargo test --locked` ve `cargo fmt --check` geçmeli.
- Yerel not: `git stash@{0} = wip-before-pull` (başlangıçtaki kirli yerel değişiklikler stash’lendi).

## Aşama 0 — Hazırlık ve hatalar (TAMAMLANDI, 1 blokaj notu)
**Yapılanlar**
- Döngü içinde move edilen değer yakalanmıyor hatası düzeltildi (`src/check.rs`).
  - `moved_states_equal(a,b)` eklendi.
  - `FnChecker::check_loop_body(body, entry)` eklendi: fixed-point sahiplik analizi (aktif borrow/loop borrow snapshot+restore, her iterasyonda `self.scopes = top.clone()`, `merge_moved` ile next_top, değişmeyince durur).
  - `Stmt::While/For/ForIn` bu analize bağlandı (For/ForIn loop değişkeni scope’u body_entry’ye dahil edilip çıkışta temizleniyor).
- Test eklendi: `tests/cli.rs::error_move_on_second_loop_iteration` (while/for/for-in; "was moved" bekler).
- `CONTRIBUTORS.md`: OpenCode korundu; `Claude: code review, loop-move bug fix` eklendi.
- `__pycache__/` silindi; `.gitignore`’a `__pycache__/` ve `*.pyc` eklendi.
- `.gitattributes` eklendi:
  - `benchmarks/** linguist-vendored`
  - `examples/**   linguist-documentation`
  - `Projects/**   linguist-documentation`
- `v1.0.0` etiketine dokunulmadı.

**Commit’ler**
- `8f29dce` Fix moved-value use after loop iteration (Co-authored-by: Claude + anomalyco)
- `639def6` Stage 0 cleanup: contributors, gitignore, gitattributes (Co-authored-by: anomalyco)

**Doğrulama**
- `cargo fmt --check` ✅
- `cargo test --locked` ✅ (88 passed, 0 failed) — son tam koşum AŞAMA 0 sonunda.

**Str-move (tamamlandı)**
- `Str` artık move tipi (`src/check.rs`: `is_move` Str içerir; struct copy hesabında Str copy sayılmaz).
- Gerçek `clone(...)` builtini eklendi (VM/native/check/compile destekli).
- String `+` ve karşılaştırmalarda (`== != < <= > >=`) Str operandları borrow-check ediliyor (yanlışlıkla move’u önlemek için; AŞAMA 1/8 ile yeniden değerlendirilecek).
- 36+ libs dosyası Str-move semantiğine uyumlu hale getirildi. `libs/*.rt` check geçiyor.
- Testler eklendi: `error_str_move_is_rejected`, `str_clone_allows_reuse`.
- Doğrulama: `cargo fmt --check` ✅, `cargo test --locked` ✅ (14+2+90 = 106 passed, 0 failed).
- Commit: `b73e785` Stage 0: make Str move and add clone builtin

## Aşama 1 — Rust tarzı sözdizimi (TAMAMLANDI, 2026-12-26)
- Hedef: `{}` bloklar, `;`, `//` yorum, `&& || !`, `else if`, match’te `=>`, `Enum::Variant`, `println!/print!`, `Vec<T>`, `String`, `<T>`. `requires/ensures` kalacak.
- Tüm `.rt` dosyaları + testlerdeki Rutter kodu dönüştürülecek; çıktılar değişmemeli.
- Büyük iş: lexer/parser/ast/check/compile/vm/native/js/c_backend/fmt/doc/lsp/prove/generics + tüm examples/libs/Projects/stdlib + tests.
- Uygulanan değişiklikler (commit `30d477d`):
  - Lexer: `Tok::Question` eklendi (`?` operatörü).
  - Parser: `Expr::Try` desteği eklendi (`try_postfix`), `parse_dot_expr_mode` ile `.` erişimi ve `?` after-call zinciri.
  - AST: `Expr::Try { expr, pos }` variantı eklendi.
  - Checker: `?` operatörü Option[T] ve Result[T, E] üzerinde tür denetimi, return tipi uygunluğu kontrolü.
  - Compiler: `Op::TryPropagate` (Option.None/Result.Err ise geriye döner, aksi halde payload’unwrap’lanır).
  - VM: `Op::TryPropagate` düzgün stack restore ile FrameStack top’una geri dönüş.
  - Native: `__rt_unwrap()` metodu (Option/Result), `?` C++ üretilen kodu; enum çözümleme (Option/Result ayrımı).
  - Generics: `infer_expr_type` Option/Result payload türü çıkarımları.
  - Prove: `Expr::Try` için hata (formal kanıtlarda desteklenmiyor).
- Doğrulama: `cargo test --locked` ✅ (107 passed, 0 failed), `cargo fmt --check` ✅.

## Aşama 2-15 (BAŞLAMADI)
- PROJE’deki sırayla. (2: Vec<Struct>/nested/recursive enum/tuple/const/static/type vb., 3: generic struct/enum+Option/Result/?, 4: trait/impl/dyn/operator overload/derive, 5: closure/iterators/HashMap/HashSet, 6: expr-if/match/loop/guards/ranges/format, 7: mod/pub/use/namespaces/multi-error, 8: refs/lifetimes/Drop/Box/Rc/Arc/RefCell, 9: attr/macros/unsafe/ptr/union/fn ptr, 10: threads/channels/mutex/atomics/Send-Sync/async-await, 11: stdlib+C backend parity+MinGW CI+default backend switch after parity, 12: Projects pure Rutter + JS interface, 13: libs ports one-by-one with COVERAGE+FFI+licenses+refs+tests, 14: prove.rs multi-param/loop invariants/calls, 15: fmt/lint/doc/LSP/VSCode/REPL/debugger/profiler/benchmark/pkg registry/cross/WASM)

## Bilinen Teknik Borç / Kısıtlar
- `c_backend.rs` sadece scalar subset (AŞAMA 11 hedefi). JS backend sınırlı.
- `prove.rs` kısıtlı (tek Int param, bounded loops) (AŞAMA 14).
- Parser şu an Python-benzeri girinti/`:` sözdizimi (AŞAMA 1’de değişecek).
- Str move semantiği henüz derleyicide uygulanmadı (yukarıdaki blokaj).
- `check_loop_body` fixed-point iterasyonu max 8 pass (pratikte yeterli; teorik uç durumlar için izlenmeli).
- Stash: `stash@{0}` mevcut (önceki kirli çalışma); dokunulmadı.

## 2026-12-26 ilerleme (master)
- Commitler: 30d477d (Stage1 Try/?), 7164534 fmt/STATUS, d31a491 List[Struct]+nested list, 548851d struct-payload+recursive enum+Box/box_new/unbox, 4552f3 generic struct/enum + nested field assign + bitwise &, 53f8f9b pub/impl/trait parse temel, 19b9c97 tuple types/literals/field access, ad6c25 basic HashMap[K,V] builtins.
- Doğrulama: cargo test --locked (96 passed) ve cargo fmt --check temiz.
- Kalan (bu turda tamamlanmadı): closure/lambda (fn value/capture), trait bound/dispatch/impl Trait for Type semantiği, pub görünürlük enforcement + modül namespace/yükleme, C backend parity, prove.rs genişletme.
- Bilinen küçük konu: aynı ifadede iki unbox(...) binary op içinde checker false-positive move üretebiliyor (workaround: ayrı let).
