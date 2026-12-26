# Phát hành bản mới (cho người bảo trì)

Bản cài cho người dùng là binary build sẵn , đăng ở
[GitHub Releases](https://github.com/FinDaHuman/OpenTrading/releases). Script cài (`install.sh`,
`install.ps1`) và `opentrading update` luôn lấy bản `releases/latest`.

## Chuẩn bị một lần: npm

Mỗi bản còn được đăng lên npm (`npm i -g @findahuman/opentrading`): gói `@findahuman/opentrading` (launcher Node; tên không scope `opentrading` bị npm từ chối vì quá giống `opentracing`) và một gói cho mỗi nền
tảng (`opentrading-windows-x64`, …) chứa binary (`cargo xtask npm`).

Workflow đăng bằng **trusted publishing**: npm nhận thẳng danh tính của workflow (OIDC), không dùng token nào. Từ bản
0.7.0 (23/12/2026), cả 10 gói đều đăng theo cách này; `release.yml` không còn `NODE_AUTH_TOKEN` và repo không cần
secret `NPM_TOKEN`. Nếu npm từ chối OIDC, job `npm` lỗi và release vẫn là nháp: sửa cấu hình rồi chạy lại job lỗi.

### Thêm một gói mới (hoặc cấu hình lại)

Cấu hình trusted publisher mới **hết hạn nếu sau 2 ngày chưa đăng được bản nào**, nên chỉ làm ngay trước khi phát
hành:

1. Trên máy của chủ gói (npm 11.15 trở lên, tài khoản bật 2FA): `npm login`, rồi `cargo xtask trust --yes`.
   Lệnh đầu hỏi 2FA trên trình duyệt; chọn bỏ qua 2FA trong 5 phút để các gói còn lại không hỏi lại. Không có
   `--yes` thì chỉ in lệnh. Cách khác: làm tay từng gói trên npmjs.com → Settings → Trusted publisher → GitHub
   Actions, repo `FinDaHuman/OpenTrading`, workflow `release.yml`, không có environment, **cho phép `npm publish`**
   (mặc định của npm chỉ cho `npm stage publish`).
2. Gói chưa từng có trên npm thì phải đăng bản đầu bằng tay từ máy chủ gói, vì trusted publisher chỉ đặt được cho gói
   đã tồn tại.
3. Ở từng gói: Settings → Publishing access → *Require two-factor authentication and disallow tokens*.

Đổi tên `release.yml` hoặc repo thì phải tạo lại cấu hình (npm so đúng tên, phân biệt hoa thường).

## Các bước

1. Mở PR đổi `version` trong `Cargo.toml` (SemVer, ví dụ `0.2.0`; chạy `cargo check` để `Cargo.lock` theo kịp) và đổi mục
   `## [Unreleased]` của `CHANGELOG.md` thành `## [0.2.0] — <ngày>` (giữ một mục `[Unreleased]` trống ở trên).
2. Merge PR khi CI xanh.
3. Từ `main` đã cập nhật, đẩy tag đúng bằng version:

   ```shell
   git tag v0.2.0
   git push origin v0.2.0
   ```

4. Workflow **Release** (`.github/workflows/release.yml`):
   - kiểm tag = version trong `Cargo.toml` và CHANGELOG có mục của version đó;
   - build 9 binary trên runner Windows, Ubuntu, macOS (`cargo xtask build --targets …`; bản Linux dùng zig để chạy được với glibc 2.17), ký ad-hoc bản macOS,
     chạy `--self-check` với bản của chính runner, nén (`cargo xtask package`);
   - tạo release **nháp** kèm các file nén + `SHA256SUMS`, ghi chú lấy từ CHANGELOG (`cargo xtask notes`);
   - job `npm` đăng các gói nền tảng, chờ npm thật sự phục vụ đủ (bản 0.5.0: 2–6 phút sau khi `npm publish` báo xong),
     mới đăng gói chính rồi chờ tiếp (bản đã có trên npm thì bỏ qua, nên chạy lại được); xong mới bỏ nháp. Release còn nháp thì `releases/latest` chưa thấy nó, nên
     không ai được báo cập nhật lên bản mà một kênh chưa có.
   - job `verify` (`verify-release.yml`) cài bản vừa phát hành trên máy thật của từng hệ điều hành và CPU: script cài,
     `ot update` từ bản trước, npm cài mới và nâng cấp, mở TUI (macOS, Linux). Chạy tay lúc nào cũng được: Actions →
     Verify release (kiểm bản mới nhất). Job này đỏ nghĩa là bản **đã phát hành** có người không cài được.
5. Job `npm` lỗi: **giữ nguyên tag**, sửa nguyên nhân (trusted publisher, npm chậm) rồi chạy lại các job lỗi
   (`gh run rerun <id> --failed`). Version đã lên npm không đăng lại được.
6. Lỗi trước khi có gì lên npm: sửa, xoá release nháp và tag (`git push --delete origin v0.2.0`), rồi đẩy tag lại.

## Chạy thử không phát hành

Actions → Release → **Run workflow** trên một nhánh: chỉ build, nén và đính các file nén vào lần chạy
(artifact), không tạo release.

Build tại máy:

```shell
cargo xtask build                          # nền tảng của máy này, kèm --version và --self-check
cargo xtask build --targets linux-arm64    # nền tảng khác (Linux cần cargo-zigbuild)
cargo xtask package                        # nén vào dist/release/
cargo xtask serve                          # phục vụ các file đó như một bản phát hành (OPENTRADING_RELEASE_BASE)
```

## Nền tảng

| Tên | Ghi chú |
| --- | --- |
| `windows-x64`, `windows-arm64` | `.zip` |
| `linux-x64`, `linux-arm64` | `.tar.gz`, glibc (chưa có bản musl/Alpine) |
| `darwin-arm64`, `darwin-x64` | `.zip`, ký ad-hoc |
| `*-x64-baseline` | Giữ cho máy đã cài bản này từ trước. Từ 0.8.0, mã trong hai bản x64 giống nhau và chạy được trên CPU không có AVX2 |

Binary chưa ký bằng chứng chỉ: Windows SmartScreen có thể cảnh báo lần đầu chạy; file tải bằng trình duyệt
trên macOS bị Gatekeeper chặn (script cài dùng `curl` nên không bị).
