package dev.diewehmut.companion;

import static dev.diewehmut.companion.GithubUpdater.*;
import static org.junit.Assert.*;

import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Rule;
import org.junit.Test;
import org.junit.rules.TemporaryFolder;

import java.io.ByteArrayInputStream;
import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.InterruptedIOException;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.MessageDigest;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.Locale;

/** Offline fixtures only. Uses Android's built-in org.json on device. */
public class GithubUpdaterTest {
    @Rule public final TemporaryFolder cache = new TemporaryFolder();

    private static final String REPO = "Orchester";
    private static final String TAG = "android-v1.0.1";
    private static final String FILE = "Orchester-Android.apk";
    private static final String DIGEST = "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad";

    private static JSONObject release(String repo, String tag) throws Exception {
        JSONArray assets = new JSONArray();
        for (String suffix : new String[] {".apk", ".apk.sha256"}) {
            String name = repo + "-Android" + suffix;
            assets.put(new JSONObject().put("name", name).put("size", 1024).put("state", "uploaded")
                    .put("browser_download_url", "https://github.com/dieWehmut/" + repo
                            + "/releases/download/" + tag + "/" + name));
        }
        return new JSONObject().put("draft", false).put("prerelease", false)
                .put("tag_name", tag).put("assets", assets);
    }

    private static Release select(JSONObject... fixtures) throws Exception {
        JSONArray response = new JSONArray();
        for (JSONObject fixture : fixtures) response.put(fixture);
        return selectRelease(REPO, response.toString());
    }

    @Test public void strictTagAndBoundedCode() {
        assertEquals(10001, versionCode(TAG));
        assertEquals(123456, versionCode("android-v12.34.56"));
        for (String tag : new String[] {"1.0.1", "v1.0.1", "android-v1.0", "android-v1.0.1-beta",
                "android-v1.0.1\n", "android-v1.0.100", "android-v1.100.0", "android-v01.0.1",
                "android-v999999.1.0", "android-v99999999999999.1.0"}) {
            assertEquals(tag, -1, versionCode(tag));
        }
    }

    @Test public void selectsHighestCompleteAndroidReleaseInUnsortedResponse() throws Exception {
        JSONObject incomplete = release(REPO, "android-v2.0.0");
        incomplete.getJSONArray("assets").remove(1);
        Release best = select(release(REPO, "v7.0.0"), release(REPO, TAG),
                release(REPO, "android-v5.0.0").put("draft", true),
                release(REPO, "android-v4.0.0").put("prerelease", true),
                release(REPO, "android-v1.10.0"), incomplete,
                release("Entwurf", "android-v3.0.0"), release(REPO, "android-v1.9.9"));
        assertEquals(11000, best.code);
        assertEquals("1.10.0", best.version);
        assertEquals(1024, best.size);
        assertEquals("https://github.com/dieWehmut/Orchester/releases/download/android-v1.10.0/" + FILE, best.url);
    }

    @Test public void bindsAssetsToTheRequestedAppAndRelease() throws Exception {
        for (String repo : new String[] {REPO, "Sandkasten", "Entwurf", "Selbstlauf"}) {
            String json = new JSONArray().put(release(repo, TAG)).toString();
            assertEquals(repo + "-Android.apk", selectRelease(repo, json).fileName);
        }
        assertThrows(UpdateException.class, () -> selectRelease("../other", "[]"));
        assertThrows(UpdateException.class, () -> select());
        JSONObject wrong = release(REPO, TAG);
        wrong.getJSONArray("assets").getJSONObject(1).put("browser_download_url", "https://example.org/hash");
        assertThrows(UpdateException.class, () -> select(wrong));
        JSONObject duplicate = release(REPO, TAG);
        duplicate.getJSONArray("assets").put(duplicate.getJSONArray("assets").get(0));
        assertThrows(UpdateException.class, () -> select(duplicate));
        JSONObject oversized = release(REPO, TAG);
        oversized.getJSONArray("assets").getJSONObject(0).put("size", Long.MAX_VALUE);
        assertThrows(UpdateException.class, () -> select(oversized));
    }

    @Test public void requiresASingleSha256sumForTheRightFilename() throws Exception {
        byte[] expected = MessageDigest.getInstance("SHA-256").digest("abc".getBytes(StandardCharsets.US_ASCII));
        assertArrayEquals(expected, checksum(DIGEST + "  " + FILE + "\n", FILE));
        assertArrayEquals(expected, checksum(DIGEST.toUpperCase(Locale.ROOT) + " *" + FILE + "\r\n", FILE));
        for (String invalid : new String[] {DIGEST, DIGEST + "  other.apk", DIGEST + "  " + FILE + ".zip",
                DIGEST.substring(1) + "  " + FILE, DIGEST + "  " + FILE + "\nextra"}) {
            assertThrows(UpdateException.class, () -> checksum(invalid, FILE));
        }
    }

    @Test public void restrictsEveryRedirectToOfficialHttpsHosts() throws Exception {
        URI base = URI.create("https://github.com/dieWehmut/Orchester/releases/download/" + TAG + "/" + FILE);
        String cdn = "https://release-assets.githubusercontent.com/github-production-release-asset/file?sig=abc";
        assertEquals(URI.create(cdn), redirect(base, cdn));
        assertEquals("github.com", redirect(base, "/release").getHost());
        for (String url : new String[] {null, "", "http://github.com/x", "//github.com.example.org/x",
                "https://github.com@example.org/file", "https://example.org@github.com/x",
                "https://objects.githubusercontent.com:8080/a", "file:///tmp/test", "https://["}) {
            assertThrows(UpdateException.class, () -> redirect(base, url));
        }
    }

    @Test public void checksActualByteCountEvenWithoutContentLength() throws Exception {
        byte[] data = {1, 2, 3};
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        copy(new ByteArrayInputStream(data), out, 3, 3, bytes -> assertEquals(3, bytes));
        assertArrayEquals(data, out.toByteArray());
        for (int expected : new int[] {-1, 2, 4}) {
            int limit = expected == -1 ? 2 : 8;
            assertThrows(UpdateException.class,
                    () -> copy(new ByteArrayInputStream(data), out, limit, expected, bytes -> {}));
        }
    }

    private static Client fixtureClient(String payload, List<String> requests) throws Exception {
        JSONObject fixture = release(REPO, TAG);
        fixture.getJSONArray("assets").getJSONObject(0).put("size", 3);
        String json = new JSONArray().put(fixture).toString();
        return (url, out, limit, expected, progress) -> {
            requests.add(url);
            String body;
            if (url.endsWith("/releases?per_page=50")) body = json;
            else if (url.endsWith(".sha256")) body = DIGEST + "  " + FILE + "\n";
            else body = payload;
            copy(new ByteArrayInputStream(body.getBytes(StandardCharsets.UTF_8)), out, limit, expected, progress);
        };
    }

    @Test public void queriesReleaseListAndVerifiesDownloadedBytesOffline() throws Exception {
        List<String> requests = new ArrayList<>();
        Client client = fixtureClient("abc", requests);
        Release latest = client.latest(REPO, bytes -> {});
        File apk = client.download(latest, cache.getRoot(), bytes -> {});
        assertTrue(apk.isFile());
        assertEquals(3L, apk.length());
        assertEquals(Arrays.asList("https://api.github.com/repos/dieWehmut/Orchester/releases?per_page=50",
                latest.url + ".sha256", latest.url), requests);
    }

    @Test public void removesCorruptTruncatedAndCancelledDownloads() throws Exception {
        File directory = cache.getRoot();
        for (String payload : new String[] {"bad", "ab", "abcd"}) {
            Client client = fixtureClient(payload, new ArrayList<>());
            Release latest = client.latest(REPO, bytes -> {});
            assertThrows(UpdateException.class, () -> client.download(latest, directory, bytes -> {}));
            assertArrayEquals(new String[0], directory.list());
        }
        Client client = fixtureClient("abc", new ArrayList<>());
        Release latest = client.latest(REPO, bytes -> {});
        assertThrows(InterruptedIOException.class, () -> client.download(latest, directory, bytes -> {
            if (bytes > 0) throw new InterruptedIOException();
        }));
        assertArrayEquals(new String[0], directory.list());
    }

    @Test public void requiresSamePackageExactNewerVersionAndCompleteCurrentSignerSet() throws Exception {
        Release release = select(release(REPO, TAG));
        Apk installed = new Apk("app", "1.0.0", 10000, "A", "B");
        Apk valid = new Apk("app", "1.0.1", 10001, "B", "A");
        verify(release, installed, valid);
        assertThrows(UpdateException.class, () -> verify(release, valid, valid));
        assertThrows(UpdateException.class,
                () -> verify(release, new Apk("app", "1.0.2", 10002, "A", "B"), valid));
        for (Apk bad : new Apk[] {new Apk("other", "1.0.1", 10001, "A", "B"),
                new Apk("app", "1.0.1", 10002, "A", "B"), new Apk("app", "1.0.2", 10001, "A", "B"),
                new Apk("app", "1.0.1", 10001), new Apk("app", "1.0.1", 10001, "A"),
                new Apk("app", "1.0.1", 10001, "B", "C"), new Apk("app", "1.0.1", 10001, "A", "B", "C")}) {
            assertThrows(UpdateException.class, () -> verify(release, installed, bad));
        }
    }
}
