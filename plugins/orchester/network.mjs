import { lookup } from 'node:dns';
import http from 'node:http';
import https from 'node:https';
import { BlockList, isIP } from 'node:net';

// Exclude special-use IPv4 ranges and allow only global unicast IPv6.
const blocked = new BlockList();
for (const [ip, bits] of [
  ['0.0.0.0', 8], ['10.0.0.0', 8], ['100.64.0.0', 10], ['127.0.0.0', 8],
  ['168.63.129.16', 32], ['169.254.0.0', 16], ['172.16.0.0', 12],
  ['192.0.0.0', 24], ['192.0.2.0', 24], ['192.88.99.0', 24], ['192.168.0.0', 16],
  ['198.18.0.0', 15], ['198.51.100.0', 24], ['203.0.113.0', 24], ['224.0.0.0', 3],
]) blocked.addSubnet(ip, bits);
for (const [ip, bits] of [['2001::', 23], ['2001:db8::', 32], ['2002::', 16], ['3fff::', 20]]) {
  blocked.addSubnet(ip, bits, 'ipv6');
}
const globalV6 = new BlockList();
globalV6.addSubnet('2000::', 3, 'ipv6');

export function isPublic(address) {
  if (isIP(address) === 4) return !blocked.check(address);
  return isIP(address) === 6 && globalV6.check(address, 'ipv6') && !blocked.check(address, 'ipv6');
}

// Resolve inside the connection's lookup hook so the checked address is the one dialed.
function publicLookup(host, options, callback) {
  lookup(host, { all: true }, (error, addresses) => {
    if (error) return callback(error);
    if (!addresses.length || addresses.some(({ address }) => !isPublic(address))) {
      return callback(new ProviderError('unsafe_address'));
    }
    const selected = addresses.find(a => a.family === 4) ?? addresses[0];
    if (options.all) callback(null, [selected]);
    else callback(null, selected.address, selected.family);
  });
}

// Only fixed local codes and numeric HTTP statuses may reach the MCP client.
export class ProviderError extends Error {}

export function post(endpoint, headers, body, signal) {
  const url = new URL(endpoint);
  const transport = url.protocol === 'https:' ? https : http;
  const payload = Buffer.from(JSON.stringify(body));
  return new Promise((resolve, reject) => {
    const req = transport.request(url, {
      method: 'POST', signal, agent: false, lookup: publicLookup, rejectUnauthorized: true,
      headers: { 'content-type': 'application/json', 'content-length': payload.length, ...headers },
    }, res => {
      res.on('error', reject);
      if (res.statusCode !== 200) {
        const code = res.statusCode >= 300 && res.statusCode < 400
          ? 'redirect_refused' : 'provider_http_' + res.statusCode;
        reject(new ProviderError(code));
        res.destroy();
        return;
      }
      let size = 0;
      const chunks = [];
      res.on('data', chunk => {
        size += chunk.length;
        if (size > 256 * 1024) {
          reject(new ProviderError('response_too_large'));
          res.destroy();
          return;
        }
        chunks.push(chunk);
      });
      res.on('end', () => resolve(Buffer.concat(chunks).toString('utf8')));
    });
    req.on('error', reject);
    req.end(payload);
  });
}
