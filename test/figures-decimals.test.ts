import { expect, test } from "bun:test"
import { answerFigures, sourceNumbers } from "../src/core/loop/figures"

/**
 * MyToDoList 43j/43z: "6,9034" bị đọc thành "6,903" (một nhóm hàng nghìn) và mất chữ số cuối, nên một con số mà
 * model chép chính xác lại hiện ra là không có căn cứ, và một con số sai có thể vô tình truy được nguồn.
 */

test("a decimal with four or more digits after the separator is read whole, in an answer", () => {
  for (const text of ["tăng 6,9034%", "tăng 6.9034%"]) {
    const [figure] = answerFigures(text)
    expect(figure?.text).toBe("6,9034%".replace(",", text.includes(".") ? "." : ","))
    expect(figure?.values).toContain(6.9034)
    expect(figure?.values).not.toContain(6903)
  }
  // Các nhóm hàng nghìn thật giữ cả hai cách đọc, như trước.
  expect(answerFigures("giá 25.350 đồng")[0]?.values).toEqual([25350, 25.35])
  expect(answerFigures("1.234.567,89 đồng")[0]?.values).toContain(1234567.89)
})

test("a decimal with four or more digits is read whole in a source text too", () => {
  const numbers = sourceNumbers("Lợi suất 6,9034% trong kỳ")
  expect(numbers.has(6.9034)).toBe(true)
  expect(numbers.has(6903)).toBe(false)
  expect(sourceNumbers("giá 1.234,5").has(1234.5)).toBe(true)
  expect(sourceNumbers("24,1 tỷ").has(24.1)).toBe(true)
  // Một danh sách số nguyên cách nhau bằng dấu phẩy trong text thường không phải là một số thập phân dài.
  const list = sourceNumbers("giá: 48500,50200 và 51800")
  expect(list.has(48500.502)).toBe(false)
  expect([...list].some((n) => n > 48500 && n < 48501)).toBe(false)
})
