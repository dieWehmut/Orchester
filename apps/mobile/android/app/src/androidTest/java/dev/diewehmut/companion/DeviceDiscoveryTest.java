package dev.diewehmut.companion;

import static org.junit.Assert.*;

import java.net.DatagramPacket;
import java.net.DatagramSocket;
import java.net.InetAddress;
import java.nio.charset.StandardCharsets;
import java.util.ArrayList;
import java.util.Arrays;
import java.util.List;
import java.util.concurrent.TimeUnit;
import org.json.JSONArray;
import org.json.JSONObject;
import org.junit.Test;

/** Uses synthetic replies and local sockets only. No live LAN, DNS or VPN required. */
public class DeviceDiscoveryTest {
    private static final String LAN_IP = "10.11.12.13";

    private static JSONObject request(DeviceDiscovery round) throws Exception {
        return new JSONObject(new String(round.request(), StandardCharsets.UTF_8));
    }

    private static JSONObject reply(DeviceDiscovery round) throws Exception {
        return request(round).put("name", "书房电脑").put("port", 7337);
    }

    private static DatagramPacket packet(String body, String ip) throws Exception {
        byte[] bytes = body.getBytes(StandardCharsets.UTF_8);
        return new DatagramPacket(bytes, bytes.length, InetAddress.getByName(ip), 48777);
    }

    @Test
    public void sendsOnlyTheFourProtocolFieldsWithAFreshNoncePerRound() throws Exception {
        DeviceDiscovery round = new DeviceDiscovery("Orchester");
        JSONObject request = request(round);
        assertEquals(4, request.length());
        assertEquals("orchester-lan", request.getString("service"));
        assertEquals(1, request.get("version"));
        assertEquals("Orchester", request.getString("app"));
        String nonce = request.getString("nonce");
        assertTrue(nonce.matches("[0-9a-f]{32}"));
        assertEquals(nonce, request(round).getString("nonce"));
        assertNotEquals(nonce, request(new DeviceDiscovery("Orchester")).getString("nonce"));
    }

    @Test
    public void eachAppAcceptsOnlyItsOwnFixedPortAndUsesTheDatagramSource() throws Exception {
        String[] apps = {"Orchester", "Sandkasten", "Entwurf", "Selbstlauf"};
        int[] ports = {7337, 18082, 48124, 48921};
        for (int i = 0; i < apps.length; i++) {
            DeviceDiscovery round = new DeviceDiscovery(apps[i]);
            JSONObject body = reply(round).put("address", "http://192.168.1.30:8888").put("network", "other");
            round.accept(packet(body.put("port", ports[(i + 1) % ports.length]).toString(), LAN_IP));
            assertEquals(0, round.results().length());
            round.accept(packet(body.put("port", ports[i]).toString(), LAN_IP));
            JSONObject device = round.results().getJSONObject(0);
            assertEquals(3, device.length());
            assertEquals("书房电脑", device.getString("name"));
            assertEquals("http://" + LAN_IP + ":" + ports[i], device.getString("address"));
            assertEquals("局域网", device.getString("network"));
        }
    }

    @Test
    public void deduplicatesByAddressAndPreservesBothRoutesForTheSameName() throws Exception {
        DeviceDiscovery round = new DeviceDiscovery("Orchester");
        String body = reply(round).toString();
        round.accept(packet(body, LAN_IP));
        round.accept(packet(body, LAN_IP));
        round.accept(packet(body, "100.127.20.99"));
        round.accept(packet(body, "100.127.20.99"));
        JSONArray devices = round.results();
        assertEquals(2, devices.length());
        assertEquals("Tailscale", devices.getJSONObject(1).getString("network"));
        assertEquals("http://100.127.20.99:7337", devices.getJSONObject(1).getString("address"));
    }

    @Test
    public void rejectsStaleRepliesWrongTypesAndWrongSourcePort() throws Exception {
        DeviceDiscovery round = new DeviceDiscovery("Orchester");
        round.accept(packet(reply(new DeviceDiscovery("Orchester")).toString(), LAN_IP));
        DatagramPacket badPort = packet(reply(round).toString(), LAN_IP);
        badPort.setPort(48778);
        round.accept(badPort);
        assertEquals(0, round.results().length());
        for (Object[] field : new Object[][] {
            {"service", "other"}, {"app", "orchester"}, {"app", "Entwurf"}, {"version", 2},
            {"version", "1"}, {"nonce", JSONObject.NULL}, {"port", "7337"}, {"port", 7337.9},
            {"name", false}, {"name", "  "}, {"name", "A\r\nB"}, {"name", "A\u202eB"}
        }) {
            JSONObject body = reply(round).put((String) field[0], field[1]);
            round.accept(packet(body.toString(), LAN_IP));
            assertEquals(body.toString(), 0, round.results().length());
        }
    }

    @Test
    public void malformedDatagramsDoNotPreventALaterValidReply() throws Exception {
        DeviceDiscovery round = new DeviceDiscovery("Orchester");
        String valid = reply(round).toString();
        round.accept(packet("{", LAN_IP));
        round.accept(packet(valid + "{}", LAN_IP));
        round.accept(packet(valid + new String(new char[1025]).replace('\0', ' '), LAN_IP));
        DatagramPacket malformed = packet(reply(round).put("name", "bad!").toString(), LAN_IP);
        byte[] bytes = malformed.getData();
        for (int i = 0; i < bytes.length; i++) {
            if (bytes[i] == '!') bytes[i] = (byte) 0xff;
        }
        round.accept(malformed);
        assertEquals(0, round.results().length());
        round.accept(packet(valid, LAN_IP));
        assertEquals(1, round.results().length());
    }

    @Test
    public void onlyRfc1918AndCarrierGradeNatIpv4AreAcceptedAsSourcesOrManualIps() throws Exception {
        DeviceDiscovery round = new DeviceDiscovery("Orchester");
        String valid = reply(round).toString();
        for (String ip : new String[] {
            "9.255.255.255", "11.0.0.0", "127.0.0.1", "169.254.1.2", "172.15.255.255", "172.32.0.0",
            "192.169.1.1", "100.63.255.255", "100.128.0.0", "0.0.0.0", "255.255.255.255", "fc00::1"
        }) {
            assertNull(ip, DeviceDiscovery.parseHint(ip));
            round.accept(packet(valid, ip));
            assertEquals(ip, 0, round.results().length());
        }
        int count = 0;
        for (String ip : new String[] {
            "10.0.0.1", "172.16.0.1", "172.31.254.254", "192.168.1.5", "100.64.0.1", "100.127.255.254"
        }) {
            assertEquals(ip, DeviceDiscovery.parseHint(ip));
            assertEquals(ip.startsWith("100."), DeviceDiscovery.tailscale(InetAddress.getByName(ip)));
            round.accept(packet(valid, ip));
            assertEquals(ip, ++count, round.results().length());
        }
    }

    @Test
    public void normalizesOnlyAHostOrAnHttpEndpointWithoutOtherUrlComponents() {
        assertEquals(LAN_IP, DeviceDiscovery.parseHint(" http://" + LAN_IP + ":7337/ "));
        assertEquals("orchester-hub", DeviceDiscovery.parseHint("Orchester-Hub"));
        assertEquals("pc-4", DeviceDiscovery.parseHint("http://PC-4:18082"));
        assertEquals("pc.tail123.ts.net", DeviceDiscovery.parseHint("PC.Tail123.ts.net."));
        for (String hint : new String[] {
            null, "", "10.5", "010.1.1.1", "10.1.1.256", "10.1.1.1:65536", "http://name@pc",
            "pc?x", "pc#x", "pc/a", "example.org", "pc.ts.net.example.org", "pc..ts.net",
            "-pc", "pc-", "https://pc", "http://[::1]", "http://8.8.8.8:7337"
        }) assertNull(hint, DeviceDiscovery.parseHint(hint));
    }

    @Test
    public void computesBroadcastFromTheActualLinkPrefix() throws Exception {
        InetAddress ip = InetAddress.getByName("192.168.35.65");
        assertEquals("192.168.47.255", DeviceDiscovery.directedBroadcast(ip, 20).getHostAddress());
        assertEquals("192.168.35.255", DeviceDiscovery.directedBroadcast(ip, 24).getHostAddress());
        assertEquals("192.168.35.67", DeviceDiscovery.directedBroadcast(ip, 30).getHostAddress());
        for (int prefix : new int[] {0, 31, 32}) assertNull(DeviceDiscovery.directedBroadcast(ip, prefix));
        assertNull(DeviceDiscovery.directedBroadcast(InetAddress.getByName("::1"), 24));
    }

    @Test(timeout = 3000)
    public void closedAndIdleSocketsShareOneTimeoutAndYieldNoDevices() throws Exception {
        DeviceDiscovery round = new DeviceDiscovery("Orchester");
        InetAddress local = InetAddress.getByName("127.0.0.1");
        DatagramSocket disconnected = new DatagramSocket(0, local);
        disconnected.close();
        try (DatagramSocket idle = new DatagramSocket(0, local)) {
            List<DatagramSocket> sockets = new ArrayList<>(Arrays.asList(disconnected, idle));
            long deadline = System.nanoTime() + TimeUnit.MILLISECONDS.toNanos(180);
            round.listen(sockets, deadline, () -> {});
            assertTrue(System.nanoTime() >= deadline);
            assertEquals(1, sockets.size());
            assertEquals(0, round.results().length());
        }
    }
}
