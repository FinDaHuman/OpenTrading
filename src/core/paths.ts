import path from "node:path"
import { BUNDLED_ROOT } from "./bundle"
import { dataDir } from "./home"

export { dataDir } from "./home"
export const authFile = () => path.join(dataDir(), "auth.json")
export const configFile = () => path.join(dataDir(), "config.json")
export const catalogCacheFile = () => path.join(dataDir(), "cache", "models.json")

/** Các skill đóng gói sẵn đi kèm OpenTrading (bản checkout, hoặc bản sao mà binary ghi ra). */
export const SKILLS_DIR = path.join(BUNDLED_ROOT, "skills")

/** Các loại subagent đóng gói sẵn (agents/<name>.md). */
export const AGENTS_DIR = path.join(BUNDLED_ROOT, "agents")
