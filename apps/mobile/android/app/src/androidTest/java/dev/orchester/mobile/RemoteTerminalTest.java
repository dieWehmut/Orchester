package dev.orchester.mobile;

import static dev.orchester.mobile.WebViewSupport.awaitBridge;
import static dev.orchester.mobile.WebViewSupport.evaluate;
import static org.junit.Assert.*;
import static org.junit.Assume.assumeTrue;

import android.os.Bundle;
import android.os.SystemClock;
import androidx.test.core.app.ActivityScenario;
import androidx.test.ext.junit.runners.AndroidJUnit4;
import androidx.test.platform.app.InstrumentationRegistry;
import java.util.UUID;
import org.json.JSONObject;
import org.junit.Test;
import org.junit.runner.RunWith;

/** Opt-in end-to-end test against a disposable Rust remote workspace on Linux. */
@RunWith(AndroidJUnit4.class)
public class RemoteTerminalTest {
    private static final String COMMAND = ".terminal-command input";
    private static final String CLOSE = ".terminal-close-process, .terminal-compact-close[aria-label='关闭进程']";

    @Test
    public void pairCreateTerminalWriteReadAndClose() throws Exception {
        Bundle args = InstrumentationRegistry.getArguments();
        assumeTrue("Supply gateway, code and workspace for the live PTY test",
            args.containsKey("gateway") || args.containsKey("code") || args.containsKey("workspace"));
        String gateway = args.getString("gateway", "");
        String code = args.getString("code", "");
        String workspace = args.getString("workspace", "");
        assertTrue("Use a private HTTP test gateway on port 18081",
            gateway.matches("http://(?:localhost|127\\.0\\.0\\.1|10\\.\\d+\\.\\d+\\.\\d+"
                + "|192\\.168\\.\\d+\\.\\d+|172\\.(?:1[6-9]|2\\d|3[01])\\.\\d+\\.\\d+):18081"));
        assertFalse("A fresh test pairing code is required", code.trim().isEmpty());
        // Also restrict the alphabet before quoting this path in the POSIX shell.
        assertTrue("Supply the canonical path of the dedicated test directory below /tmp",
            workspace.matches("/tmp/[a-zA-Z0-9_.-]+(?:/[a-zA-Z0-9_.-]+)*")
                && !workspace.matches(".*/\\.{1,2}(/.*)?"));

        String nonce = UUID.randomUUID().toString().replace("-", "").substring(0, 12);
        String marker = "orchester-mobile-" + nonce + ".txt";
        try (ActivityScenario<MainActivity> app = ActivityScenario.launch(MainActivity.class)) {
            awaitBridge(app);
            await(app, "launch", "!document.querySelector('.launch-screen')");
            assertEquals("Use a dedicated test profile without saved computers", "true",
                evaluate(app, "!document.querySelector('.device-dashboard')"));
            click(app, ".page-content > .primary-button.full-button");
            fill(app, ".form-panel input[inputmode=url]", gateway);
            fill(app, ".form-panel input[autocomplete=nickname]", "android-pty-" + nonce);
            fill(app, ".form-panel input[type=password]", code);
            click(app, ".form-panel .primary-button");
            await(app, "pairing", "document.querySelector('.device-dashboard .row-copy small')?.textContent === "
                + JSONObject.quote(gateway) + " && document.querySelector('.connection-badge')?.dataset.status === 'connected'");
            click(app, ".device-dashboard .output-actions button:first-child");
            String project = "Array.from(document.querySelectorAll('.project-grid article'))"
                + ".find(card => card.querySelector('.project-path')?.textContent === " + JSONObject.quote(workspace) + ")";
            await(app, "exact test project", project + "?.querySelector('.project-terminal-new:enabled')");
            assertEquals("Failed to create a fresh terminal", "true", evaluate(app,
                "(() => { const button = " + project + "?.querySelector('.project-terminal-new:enabled');"
                + " if (!button) return false; button.click(); return true; })()"));
            try {
                await(app, "connected project PTY", "document.querySelector('.terminal-context-copy small')?.textContent === "
                    + JSONObject.quote(workspace) + " && document.querySelector('.terminal-connection')?.dataset.connected === 'true'"
                    + " && document.querySelector('.terminal-command input:enabled')");
                // Only the real shell combines these fragments. Neither expected line occurs
                // in the echoed command, and noclobber protects a pre-existing marker.
                String inWorkspace = "[ \"$(pwd -P)\" = '" + workspace + "' ] && ";
                sendLine(app, inWorkspace + "(set -C && printf 'MOB%s\\n' 'ILE" + nonce + "' > " + marker
                    + ") && printf 'WRO%s\\n' 'TE" + nonce + "'");
                awaitOutput(app, "WROTE" + nonce);
                sendLine(app, inWorkspace + "cat " + marker);
                awaitOutput(app, "MOBILE" + nonce);
            } finally {
                // On a failed assertion, still stop the new shell if the UI acquired one.
                if ("true".equals(evaluate(app, "!!document.querySelector(" + JSONObject.quote(CLOSE) + ")"))) {
                    click(app, CLOSE);
                    click(app, ".terminal-confirm .tonal-button");
                }
            }
            await(app, "confirmed process close and drained PTY exit",
                "document.querySelector('.terminal-exit')?.textContent.trim() === '已关闭'"
                + " && document.querySelector('.terminal-connection')?.textContent.trim() === '会话已结束'"
                + " && !document.querySelector('.terminal-command')");
        }
    }

    private static void sendLine(ActivityScenario<MainActivity> app, String command) throws Exception {
        fill(app, COMMAND, command);
        click(app, ".terminal-command button");
        await(app, "command submitted", "document.querySelector('.terminal-command input')?.value === ''");
    }

    private static void awaitOutput(ActivityScenario<MainActivity> app, String line) throws Exception {
        await(app, "xterm output " + line, "Array.from(document.querySelectorAll('.terminal-surface .xterm-rows > div'))"
            + ".some(row => row.textContent.trim() === " + JSONObject.quote(line) + ")");
    }

    private static void fill(ActivityScenario<MainActivity> app, String selector, String value) throws Exception {
        await(app, "input " + selector, "(() => { const field = document.querySelector(" + JSONObject.quote(selector) + ");"
            + " if (!field || field.disabled || !field.getClientRects().length) return false;"
            + " field.value = " + JSONObject.quote(value) + "; field.dispatchEvent(new Event('input', {bubbles:true}));"
            + " return true; })()");
    }

    private static void click(ActivityScenario<MainActivity> app, String selector) throws Exception {
        await(app, "click " + selector, "(() => { const button = Array.from(document.querySelectorAll("
            + JSONObject.quote(selector) + ")).find(b => !b.disabled && b.getClientRects().length);"
            + " if (!button) return false; button.click(); return true; })()");
    }

    private static void await(ActivityScenario<MainActivity> app, String step, String expression) throws Exception {
        long deadline = SystemClock.elapsedRealtime() + 30000;
        while (SystemClock.elapsedRealtime() < deadline) {
            if ("true".equals(evaluate(app, "Boolean(" + expression + ")"))) return;
            SystemClock.sleep(100);
        }
        // Keep pairing inputs, terminal contents and native credentials out of failures.
        fail("Timed out during " + step + ". UI " + evaluate(app, "({page:document.querySelector('h1')?.textContent,"
            + "connection:document.querySelector('.terminal-connection')?.textContent,"
            + "error:!!document.querySelector('[role=alert]')})"));
    }
}
