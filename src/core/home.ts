import os from "node:os"
import path from "node:path"

/**
 * Thư mục state cấp người dùng. Nằm ngoài repo để key không bao giờ lọt vào git.
 *
 * Được phân giải ở mỗi lần gọi, không phải một lần lúc import: `OPENTRADING_HOME` có thể được đặt sau khi
 * module này được nạp lần đầu (bun test chạy mọi file test trong một tiến trình và mỗi file
 * trỏ nó tới thư mục temp riêng), và một giá trị bị cố định lúc import sẽ lặng lẽ gửi
 * các thao tác đọc và ghi tới thư mục sai — hoặc tới một thư mục đã bị xoá.
 */
export const dataDir = () => process.env.OPENTRADING_HOME ?? path.join(os.homedir(), ".opentrading")
