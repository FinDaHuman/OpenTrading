import { readFileSync } from "node:fs"
import path from "node:path"
import { BUNDLED_ROOT } from "../bundle"

/**
 * Đồng hồ phiên giao dịch (HarnessPlan §4.2, lớp 2). Lịch là dữ liệu trong
 * market/calendar.json, không bao giờ hard-code: quy định của sàn thay đổi (KRX, lộ trình CCP).
 */

export interface Slot {
  from: string
  to: string
  phase: string
  label: string
}

export interface Calendar {
  verified: boolean
  note: string
  asof: string
  timezone: string
  /** Khoảng (bao gồm hai đầu) được hỗ trợ bởi các thông báo nghỉ lễ có nguồn; việc xác minh khung giờ phiên là riêng. */
  holidayRange?: { from: string; to: string }
  holidaySources?: { url: string; published: string; scope: string }[]
  holidays: string[]
  exchanges: Record<string, Slot[]>
}

/** Thứ quyết định đồng hồ có cần gửi lại không: ngày và giai đoạn của từng sàn. */
export interface ClockSnapshot {
  date: string
  phases: Record<string, string>
}

export const CALENDAR_FILE = path.join(BUNDLED_ROOT, "market", "calendar.json")

export function loadCalendar(file = CALENDAR_FILE): Calendar {
  return JSON.parse(readFileSync(file, "utf8")) as Calendar
}

const WEEKDAYS = ["Sunday", "Monday", "Tuesday", "Wednesday", "Thursday", "Friday", "Saturday"]

/** Các phần của giờ thực theo múi giờ của lịch. */
function localParts(now: Date, timezone: string) {
  const parts = Object.fromEntries(
    new Intl.DateTimeFormat("en-GB", {
      timeZone: timezone,
      year: "numeric",
      month: "2-digit",
      day: "2-digit",
      hour: "2-digit",
      minute: "2-digit",
      hourCycle: "h23",
    })
      .formatToParts(now)
      .map((p) => [p.type, p.value]),
  )
  const date = `${parts.year}-${parts.month}-${parts.day}`
  const weekday = new Date(`${date}T00:00:00Z`).getUTCDay()
  return { date, time: `${parts.hour}:${parts.minute}`, weekday }
}

export interface ClockState {
  snapshot: ClockSnapshot
  date: string
  time: string
  weekday: string
  tradingDay: boolean
  exchanges: { name: string; phase: string; label: string }[]
}

export function clockState(now: Date, calendar: Calendar = loadCalendar()): ClockState {
  const { date, time, weekday } = localParts(now, calendar.timezone)
  const tradingDay = weekday >= 1 && weekday <= 5 && !calendar.holidays.includes(date)
  const exchanges = Object.entries(calendar.exchanges).map(([name, slots]) => {
    if (!tradingDay) return { name, phase: "closed-day", label: "no trading today" }
    const slot = slots.find((s) => time >= s.from && time < s.to)
    if (slot) return { name, phase: slot.phase, label: `${slot.label}, until ${slot.to}` }
    const first = slots[0]
    if (first && time < first.from) return { name, phase: "pre-open", label: `not open yet, opens at ${first.from}` }
    return { name, phase: "closed", label: "closed" }
  })
  return {
    snapshot: { date, phases: Object.fromEntries(exchanges.map((e) => [e.name, e.phase])) },
    date,
    time,
    weekday: WEEKDAYS[weekday]!,
    tradingDay,
    exchanges,
  }
}

export function sameSnapshot(a?: ClockSnapshot, b?: ClockSnapshot) {
  return Boolean(a && b) && JSON.stringify(a) === JSON.stringify(b)
}

export function renderClock(state: ClockState, calendar: Calendar = loadCalendar()) {
  const [y, m, d] = state.date.split("-")
  const lines = [
    `As of ${state.time} (Vietnam time), ${state.weekday} ${d}/${m}/${y}.${state.tradingDay ? "" : " Today is not a trading day."}`,
    ...state.exchanges.map((e) => `${e.name}: ${e.label}`),
    "This block is resent only when the session phase changes; call current_time for the exact time.",
  ]
  if (!calendar.verified) lines.push(`(Trading calendar not verified, data up to ${calendar.asof}: remind the user to check the exchange's notices.)`)
  if (calendar.holidayRange && (state.date < calendar.holidayRange.from || state.date > calendar.holidayRange.to)) {
    lines.push(`(Holiday calendar not verified for ${state.date}; sourced range ${calendar.holidayRange.from} to ${calendar.holidayRange.to}. Check the exchange notices before treating this as a trading day.)`)
  }
  return lines.join("\n")
}
