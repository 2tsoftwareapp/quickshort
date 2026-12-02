# Windows UAT Script — smoke test cho v1.0.0

Checklist thực thi tuyến tính trên máy Windows thật (10/11). Mỗi bước có **hành động**,
**expected** và **evidence** cần lưu lại. Mục tiêu: đủ bằng chứng để tag `v1.0.0` hoặc
có danh sách blocker cụ thể. Thời lượng dự kiến ~30 phút.

## 0. Chuẩn bị

- [ ] Xác định phiên bản đang cài (nếu có): Settings → Apps → Quickshort, hoặc
  `C:\Program Files\Quickshort` (installer ghi vào Program Files) — ghi lại version cũ.
- [ ] Tải installer mới nhất:

```powershell
Invoke-WebRequest -Uri "https://github.com/2tsoftwareapp/quickshort/releases/download/v0.4.3/Quickshort-Windows-Setup.exe" -OutFile "$env:USERPROFILE\Downloads\Quickshort-Windows-Setup.exe"
```

- [ ] Ghi nhận hệ thống: Windows 10 hay 11, build (`winver`), scale factor của màn hình
  chính (100%/125%/150%/200%), single hay multi-monitor.

## 1. Install + SmartScreen

1. Chạy `Quickshort-Windows-Setup.exe` từ Explorer (double-click).
2. **Expected**: SmartScreen xuất hiện "Windows protected your PC" (vì installer chưa signed).
3. Bấm **More info → Run anyway**.
4. **Expected**: installer NSIS chạy xong không lỗi; app tự khởi động sau install.
5. **Evidence**: screenshot màn hình SmartScreen + màn hình installer hoàn tất.

## 2. First launch + tray

1. **Expected**: icon Quickshort xuất hiện trong system tray (có thể trong overflow "^").
2. **Không được có** hộp thoại lỗi nào sau khởi động — đặc biệt chú ý hiện tượng
  "input trap" (v0.4.2 đã fix: máy như không nhận chuột/phím sau install).
3. Click icon tray → menu hiện: Capture, Fullscreen, Recent Captures, Settings,
  Check for Updates, Quit.
4. **Evidence**: screenshot tray menu mở.

## 3. Region capture end-to-end

1. Mở sẵn một cửa sổ có text (trình duyệt/Notepad).
2. Bấm **PrintScreen** (hoặc Ctrl+Shift+S nếu PrintScreen bị app khác chiếm).
3. **Expected**: overlay chọn vùng hiện, màn hình tối đi ngoài vùng chọn.
4. Kéo chọn một vùng có chữ → toolbar annotation hiện.
5. Vẽ thử: 1 arrow, 1 rect, 1 step number, thử blur một vùng nhỏ, undo 1 lần.
6. Bấm **Enter** (Done).
7. **Expected**:
   - File PNG xuất hiện trong `%USERPROFILE%\Pictures\quickshort\`
   - Quick-access card hiện với thumbnail (Copy/Open/Share)
   - Ảnh đã copy vào clipboard — paste thử vào Notepad/Word được
8. **Evidence**: file PNG trên disk + screenshot card.

## 4. Fullscreen capture

1. Bấm **Ctrl+Shift+F**.
2. **Expected**: ảnh full màn hình lưu thẳng vào thư mục captures, không qua overlay.
3. Mở ảnh kiểm tra: đúng độ phân giải vật lý, không mờ do scale.

## 5. OCR (Windows.Media.Ocr)

1. Capture một vùng có chữ (theo bước 3).
2. Trên toolbar overlay bấm **OCR** (hoặc `Ctrl+T`).
3. **Expected**: toast báo đã copy text; paste vào Notepad ra đúng chữ trong ảnh.
4. **Đây là validation quan trọng** — OCR Windows trước giờ mới compile-verify,
   chưa chạy thật. Ghi lại cả trường hợp engine báo thiếu language pack nếu có.
5. **Evidence**: đoạn text paste được + screenshot toast.

## 6. Album chrome + Share Link

1. Chụp 2–3 capture để có nhiều ảnh.
2. Mở album/chrome fan (theo cách của app — tray hoặc cạnh màn hình).
3. **Expected**: thumbnails của các capture vừa rồi xếp fan đúng, không lỗi render.
4. Click phải một thumbnail → **Share Link**.
5. **Expected**: link `share.2tsoftware.app` copy vào clipboard; mở trình duyệt xem được ảnh.
6. Share lần nữa → **Revoke**; mở lại link → **expected**: không còn xem được.
7. **Evidence**: link share + screenshot ảnh xem được trong browser + sau revoke.

## 7. Editor `.qsdoc`

1. Capture vùng → bấm **E** mở editor.
2. **Expected**: editor mở với annotation vẫn là layer editable.
3. Save As → đặt tên `.qsdoc` — kiểm tra **file dialog** (nay đi qua rfd 0.17):
   mở được, chọn thư mục được, save được.
4. Mở lại file `.qsdoc` đó bằng double-click trong Explorer.
5. **Test duplicate-open (fix v0.4.2)**: mở cùng một file `.qsdoc` hai lần nhanh —
   **expected**: chỉ một cửa sổ editor cho file đó, không spawn trùng.
6. **Evidence**: screenshot editor với layers panel.

## 8. Recording (nếu có ffmpeg)

1. Kiểm tra `ffmpeg -version` trong PowerShell.
2. Nếu có: chọn vùng → Record → quay ~5s → stop.
3. **Expected**: file `.mp4` trong thư mục captures, mở được, không rác frame.
4. Nếu không có ffmpeg: bấm Record — **expected**: báo lỗi rõ ràng, không crash.

## 9. Check for Updates

1. Tray → **Check for Updates**.
2. **Expected**: báo "đang ở bản mới nhất" (vì đang chạy bản mới nhất) hoặc dialog
   update hợp lệ — quan trọng nhất là không crash, không treo.

## 10. Khởi động lại máy (nếu làm được)

1. Bật "Launch at login" trong Settings → khởi động lại Windows.
2. **Expected**: sau login, app tự chạy, tray có mặt, **không input trap**
  (regression test cho fix v0.4.2), hotkey dùng được ngay.

## Evidence cần thu thập khi có lỗi

- File log: nội dung console khi chạy `quickshort.exe` từ PowerShell với
  `$env:RUST_LOG="debug"` nếu tái hiện được.
- Ảnh chụp màn hình lỗi + bước tái hiện.
- `%USERPROFILE%\Pictures\quickshort\` — trạng thái file sau lỗi.
- Windows build, scale factor, GPU (nếu lỗi render).

## Ma trận tuỳ chọn (nếu có thời gian)

| Case | Cần test |
|---|---|
| Scale 100% vs 150% | capture đúng vùng chọn, không lệch pixel |
| Multi-monitor | kéo vùng chọn xuyên hai màn hình |
| Ứng dụng fullscreen (video/game) | capture vẫn hoạt động |
| Lock screen sau idle | app không crash khi máy lock/unlock |
