import { readdir } from "node:fs/promises"
import path from "node:path"
import { loadConfig, saveConfig } from "../config"

/**
 * Memory cũ ("Memory cũ", provider "file": một tool của model đề xuất ghi nhớ và một hook lưu
 * "Ghi nhớ: …") đã bị gỡ trong spec 007. Config vẫn còn ghi tên nó được đọc là notebook ở mọi nơi
 * (memoryChoiceOf); TUI gọi hàm này một lần lúc khởi động để ghi "notebook" trở lại và báo điều đó, trong một bước, để
 * thông báo hiện đúng một lần. Các file cũ không bao giờ bị động tới.
 *
 * Trả về thông báo, hoặc undefined khi không có gì để chuyển.
 */
export async function migrateLegacyMemory(home: string): Promise<string | undefined> {
  if ((await loadConfig()).memory?.provider !== "file") return undefined
  const folder = path.join(home, "memory")
  const files = await readdir(folder)
    .then((names) => names.filter((n) => n.endsWith(".md")).length)
    .catch(() => 0)
  const where =
    files > 0
      ? ` ${files} ghi chú cũ vẫn nằm nguyên ở ${folder}; muốn dùng tiếp thì chép sang bằng /nho (ràng buộc, cách trình bày) hoặc /baihoc.`
      : ""
  try {
    await saveConfig((current) => ({ memory: { ...current.memory, provider: "notebook" } }))
  } catch (error) {
    return `Memory cũ đã được gỡ; lần này dùng Sổ ghi nhớ nhưng chưa ghi được cấu hình (${(error as Error).message}), lần sau sẽ thử lại.${where}`
  }
  return `Memory cũ đã được gỡ; OpenTrading chuyển sang Sổ ghi nhớ (xem, sửa bằng /memory; lưu bằng /nho, /luandiem, /baihoc).${where}`
}
