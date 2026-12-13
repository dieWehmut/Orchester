import { lookup } from 'node:dns';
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
export function publicLookup(host, options, callback) {
  lookup(host, { all: true }, (error, addresses) => {
    if (error) return callback(error);
    if (!addresses.length || addresses.some(({ address }) => !isPublic(address))) {
      return callback(new Error('unsafe_address'));
    }
    const selected = addresses.find(a => a.family === 4) ?? addresses[0];
    if (options.all) callback(null, [selected]);
    else callback(null, selected.address, selected.family);
  });
}
