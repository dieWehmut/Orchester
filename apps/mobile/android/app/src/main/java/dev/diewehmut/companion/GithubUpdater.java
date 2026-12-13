package dev.diewehmut.companion;

import android.content.pm.PackageInfo;
import android.content.pm.PackageManager;
import android.content.pm.Signature;
import android.os.Build;

import org.json.JSONArray;
import org.json.JSONException;
import org.json.JSONObject;

import java.io.ByteArrayOutputStream;
import java.io.File;
import java.io.FileOutputStream;
import java.io.IOException;
import java.io.InputStream;
import java.io.OutputStream;
import java.net.URI;
import java.nio.charset.StandardCharsets;
import java.security.DigestOutputStream;
import java.security.MessageDigest;
import java.security.NoSuchAlgorithmException;
import java.util.Arrays;
import java.util.HashSet;
import java.util.Set;
import java.util.regex.Matcher;
import java.util.regex.Pattern;

import javax.net.ssl.HttpsURLConnection;

/** User-initiated updates from the public Android releases of the companion apps. */
public final class GithubUpdater {
    private static final int MAX_JSON = 8 * 1024 * 1024;
    private static final int MAX_CHECKSUM = 4096;
    private static final int MAX_APK = 256 * 1024 * 1024;
    // Two decimal places each for minor and patch. Reject aliases and versionCode collisions.
    private static final Pattern TAG = Pattern.compile(
            "android-v(0|[1-9][0-9]{0,5})\\.(0|[1-9][0-9]?)\\.(0|[1-9][0-9]?)");

    static final class UpdateException extends IOException {
        UpdateException(String message) { super(message); }
    }

    static final class Release {
        final String version;
        final int code;
        final String fileName;
        final String url;
        final long size;

        Release(String tag, int code, String fileName, String url, long size) {
            this.version = tag.substring("android-v".length());
            this.code = code;
            this.fileName = fileName;
            this.url = url;
            this.size = size;
        }
    }

    private static String repository(String repo) throws UpdateException {
        if (!Arrays.asList("Orchester", "Entwurf", "Sandkasten", "Selbstlauf").contains(repo)) {
            throw new UpdateException("无法识别此应用的更新仓库。");
        }
        return "dieWehmut/" + repo;
    }

    static int versionCode(String tag) {
        Matcher m = TAG.matcher(tag);
        if (!m.matches()) return -1;
        long code = Long.parseLong(m.group(1)) * 10000 + Integer.parseInt(m.group(2)) * 100
                + Integer.parseInt(m.group(3));
        return code > 0 && code <= Integer.MAX_VALUE ? (int) code : -1;
    }

    static Release selectRelease(String repo, String json) throws JSONException, UpdateException {
        String base = "https://github.com/" + repository(repo) + "/releases/download/";
        String name = repo + "-Android.apk";
        JSONArray releases = new JSONArray(json);
        Release best = null;
        for (int i = 0; i < releases.length(); i++) {
            JSONObject release = releases.optJSONObject(i);
            if (release == null || !Boolean.FALSE.equals(release.opt("draft"))
                    || !Boolean.FALSE.equals(release.opt("prerelease"))) continue;
            String tag = release.optString("tag_name");
            int code = versionCode(tag);
            if (code < 0 || (best != null && code <= best.code)) continue;

            JSONArray assets = release.optJSONArray("assets");
            if (assets == null) continue;
            // Bind both downloads to this exact repository and tag, never an arbitrary URL in JSON.
            String url = base + tag + "/" + name;
            long size = assetSize(assets, name, url, MAX_APK);
            if (size > 0 && assetSize(assets, name + ".sha256", url + ".sha256", MAX_CHECKSUM) > 0) {
                best = new Release(tag, code, name, url, size);
            }
        }
        if (best == null) throw new UpdateException("未找到包含安装包和校验文件的 Android 正式版。");
        return best;
    }

    private static long assetSize(JSONArray assets, String name, String url, int limit) {
        long size = -1;
        for (int i = 0; i < assets.length(); i++) {
            JSONObject asset = assets.optJSONObject(i);
            if (asset == null || !name.equals(asset.optString("name"))) continue;
            if (size != -1 || !url.equals(asset.optString("browser_download_url"))
                    || !"uploaded".equals(asset.optString("state", "uploaded"))) return -1;
            size = asset.optLong("size", -1);
            if (size <= 0 || size > limit) return -1;
        }
        return size;
    }

    static byte[] checksum(String text, String fileName) throws UpdateException {
        // GNU sha256sum writes two spaces for text files and a space plus '*' for binary files.
        if (!text.matches("[0-9a-fA-F]{64} [ *]" + Pattern.quote(fileName) + "(?:\\r?\\n)?")) {
            throw new UpdateException("校验文件格式或安装包名称有误，已停止更新。");
        }
        byte[] bytes = new byte[32];
        for (int i = 0; i < bytes.length; i++) {
            bytes[i] = (byte) Integer.parseInt(text.substring(2 * i, 2 * i + 2), 16);
        }
        return bytes;
    }

    static URI redirect(URI from, String location) throws UpdateException {
        if (location != null && !location.isEmpty()) {
            try {
                URI to = from.resolve(location);
                String host = to.getHost();
                if ("https".equalsIgnoreCase(to.getScheme()) && to.getUserInfo() == null
                        && (to.getPort() == -1 || to.getPort() == 443)
                        && ("github.com".equalsIgnoreCase(host)
                        || "release-assets.githubusercontent.com".equalsIgnoreCase(host)
                        || "objects.githubusercontent.com".equalsIgnoreCase(host)
                        || "github-releases.githubusercontent.com".equalsIgnoreCase(host))) {
                    return to;
                }
            } catch (IllegalArgumentException ignored) {
                // Malformed Location headers fail closed, just like off-site redirects.
            }
        }
        throw new UpdateException("GitHub 返回了不受信任的下载地址。");
    }

    interface Progress {
        void report(long bytes) throws IOException;
    }

    static void copy(InputStream input, OutputStream output, long limit, long expected, Progress progress)
            throws IOException {
        byte[] buffer = new byte[64 * 1024];
        long total = 0;
        int read;
        while ((read = input.read(buffer)) != -1) {
            total += read;
            if (total > limit || (expected > 0 && total > expected)) {
                throw new UpdateException("下载文件大小超出限制。");
            }
            output.write(buffer, 0, read);
            progress.report(total);
        }
        if (total == 0 || (expected > 0 && total != expected)) {
            throw new UpdateException("下载文件不完整，请重试。");
        }
    }

    private static void get(String url, OutputStream output, int limit, long expected, Progress progress)
            throws IOException {
        URI uri = URI.create(url);
        boolean api = "api.github.com".equals(uri.getHost());
        for (int hops = 0; hops <= 5; hops++) {
            progress.report(0);
            HttpsURLConnection connection = (HttpsURLConnection) uri.toURL().openConnection();
            try {
                connection.setRequestMethod("GET");
                connection.setInstanceFollowRedirects(false);
                connection.setUseCaches(false);
                connection.setConnectTimeout(15000);
                connection.setReadTimeout(30000);
                connection.setRequestProperty("User-Agent", "Android-Companion-Updater");
                connection.setRequestProperty("Accept-Encoding", "identity");
                if (api) connection.setRequestProperty("Accept", "application/vnd.github+json");
                int status = connection.getResponseCode();
                if (!api && (status == 301 || status == 302 || status == 303 || status == 307 || status == 308)) {
                    uri = redirect(uri, connection.getHeaderField("Location"));
                    continue;
                }
                if (status == 403 || status == 429) {
                    throw new UpdateException("GitHub 暂时限制了访问，请稍后重试。");
                }
                if (status != 200) throw new UpdateException("GitHub 请求失败（HTTP " + status + "）。");
                long length = connection.getContentLengthLong();
                if (length > limit || (length >= 0 && expected > 0 && length != expected)) {
                    throw new UpdateException("下载文件大小异常，已停止更新。");
                }
                try (InputStream input = connection.getInputStream()) {
                    copy(input, output, limit, expected > 0 ? expected : length, progress);
                }
                return;
            } finally {
                connection.disconnect();
            }
        }
        throw new UpdateException("GitHub 下载重定向次数过多。");
    }

    private static String getText(String url, int limit, Progress progress) throws IOException {
        ByteArrayOutputStream out = new ByteArrayOutputStream();
        get(url, out, limit, -1, progress);
        return new String(out.toByteArray(), StandardCharsets.UTF_8);
    }

    private static Release latest(String repo, Progress progress) throws IOException, JSONException {
        String url = "https://api.github.com/repos/" + repository(repo) + "/releases?per_page=50";
        return selectRelease(repo, getText(url, MAX_JSON, progress));
    }

    private static void download(Release release, File file, Progress progress)
            throws IOException, NoSuchAlgorithmException {
        byte[] expected = checksum(getText(release.url + ".sha256", MAX_CHECKSUM, progress), release.fileName);
        MessageDigest digest = MessageDigest.getInstance("SHA-256");
        try (DigestOutputStream out = new DigestOutputStream(new FileOutputStream(file), digest)) {
            get(release.url, out, MAX_APK, release.size, progress);
        }
        if (!MessageDigest.isEqual(digest.digest(), expected)) {
            throw new UpdateException("安装包 SHA-256 校验失败，请重新下载。");
        }
    }

    static final class Apk {
        final String packageName;
        final String version;
        final long code;
        final Set<String> signers;

        Apk(String packageName, String version, long code, String... certificates) {
            this.packageName = packageName;
            this.version = version;
            this.code = code;
            this.signers = new HashSet<>(Arrays.asList(certificates));
        }
    }

    @SuppressWarnings("deprecation")
    private static int signingFlags() {
        return Build.VERSION.SDK_INT >= 28 ? PackageManager.GET_SIGNING_CERTIFICATES
                : PackageManager.GET_SIGNATURES;
    }

    @SuppressWarnings("deprecation")
    private static Apk identity(PackageInfo info) throws UpdateException {
        if (info == null) throw new UpdateException("无法读取安装包，请检查文件是否完整。");
        long code = info.versionCode;
        Signature[] signatures;
        if (Build.VERSION.SDK_INT >= 28) {
            code = info.getLongVersionCode();
            // Only the current signers count. A shared certificate in the history is insufficient.
            signatures = info.signingInfo == null ? null : info.signingInfo.getApkContentsSigners();
        } else {
            signatures = info.signatures;
        }
        if (signatures == null || signatures.length == 0) throw new UpdateException("无法读取安装包签名。");
        String[] signers = new String[signatures.length];
        for (int i = 0; i < signatures.length; i++) {
            if (signatures[i] == null) throw new UpdateException("签名证书无效。");
            signers[i] = signatures[i].toCharsString();
        }
        return new Apk(info.packageName, info.versionName, code, signers);
    }

    static void verify(Release release, Apk installed, Apk candidate) throws UpdateException {
        if (!installed.packageName.equals(candidate.packageName)) {
            throw new UpdateException("安装包与当前应用的包名不符，已停止更新。");
        }
        if (candidate.code <= installed.code || candidate.code != release.code
                || !release.version.equals(candidate.version)) {
            throw new UpdateException("安装包版本与发布信息不符或未高于当前版本，已停止更新。");
        }
        if (candidate.signers.isEmpty() || candidate.signers.contains("")
                || !candidate.signers.equals(installed.signers)) {
            throw new UpdateException("安装包签名与当前应用不一致，已停止更新。请使用相同签名的版本。");
        }
    }
}
