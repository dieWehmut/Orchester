// @vitest-environment jsdom
import { afterEach, beforeEach, expect, it, vi } from "vitest";
import {
  HISTORY_RETURN_TIMEOUT_MS,
  isHistoryReturning,
  returnThroughHistory,
} from "../src/history";

beforeEach(() => {
  vi.useFakeTimers();
  vi.spyOn(window.history, "back").mockImplementation(() => {});
});

afterEach(async () => {
  window.dispatchEvent(new PopStateEvent("popstate"));
  await vi.runAllTimersAsync();
  vi.restoreAllMocks();
  vi.useRealTimers();
});

it("shares one traversal between callers until popstate arrives", async () => {
  const first = returnThroughHistory();
  const second = returnThroughHistory();
  expect(second).toBe(first);
  expect(isHistoryReturning()).toBe(true);
  expect(window.history.back).toHaveBeenCalledTimes(1);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await expect(first).resolves.toBeUndefined();
  expect(isHistoryReturning()).toBe(false);
  expect(vi.getTimerCount()).toBe(0);
});

it("resets the pending traversal when no popstate arrives before the timeout", async () => {
  const stuck = returnThroughHistory();
  expect(isHistoryReturning()).toBe(true);
  await vi.advanceTimersByTimeAsync(HISTORY_RETURN_TIMEOUT_MS);
  await expect(stuck).resolves.toBeUndefined();
  expect(isHistoryReturning()).toBe(false);
  expect(vi.getTimerCount()).toBe(0);
  const next = returnThroughHistory();
  expect(returnThroughHistory()).toBe(next);
  expect(window.history.back).toHaveBeenCalledTimes(2);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await next;
  expect(isHistoryReturning()).toBe(false);
});

it("ignores a popstate that arrives after the failed traversal timed out", async () => {
  const first = returnThroughHistory();
  await vi.advanceTimersByTimeAsync(HISTORY_RETURN_TIMEOUT_MS);
  await first;
  expect(isHistoryReturning()).toBe(false);
  window.dispatchEvent(new PopStateEvent("popstate"));
  expect(isHistoryReturning()).toBe(false);
  const second = returnThroughHistory();
  expect(isHistoryReturning()).toBe(true);
  window.dispatchEvent(new PopStateEvent("popstate"));
  await second;
  expect(isHistoryReturning()).toBe(false);
  expect(window.history.back).toHaveBeenCalledTimes(2);
});
