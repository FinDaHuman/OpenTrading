import type { Playbook } from "../types"
import { kiemChung } from "./kiem-chung"
import { nganh } from "./nganh"
import { sangLoc } from "./sang-loc"
import { tranhBien } from "./tranh-bien"

/** Các playbook đóng gói sẵn (TypeScript tin cậy, chạy trực tiếp). Các playbook được lưu/do model viết sẽ có sau, chạy trong sandbox. */
export const PLAYBOOKS: Playbook[] = [sangLoc, kiemChung, tranhBien, nganh]
