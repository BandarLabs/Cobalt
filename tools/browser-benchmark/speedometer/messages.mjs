// The Mac process writes a length, a kind, a tab number and the fields.
// Always drain the entire stream. Only status, requests and questions need
// decoding here. A multi-megabyte tile often arrives in dozens of reads.
export function messages(receive, counts) {
    const header = Buffer.alloc(5);
    let used = 0, length = 0, packet;
    return chunk => {
        counts.bytes += chunk.length;
        let at = 0;
        while (at < chunk.length) {
            if (used < header.length) {
                const n = chunk.copy(header, used, at, at + header.length - used);
                used += n;
                at += n;
                if (used < header.length) break;
                length = header.readUInt32BE() + 4;
                if (length < 9 || length > 128 * 1024 * 1024) throw Error('Invalid engine frame');
                const kind = String.fromCharCode(header[4]);
                if (kind === 'S' || kind === 'R' || kind === 'Q') {
                    packet = Buffer.alloc(length);
                    header.copy(packet);
                }
            }
            const n = Math.min(length - used, chunk.length - at);
            if (packet) chunk.copy(packet, used, at, at + n);
            used += n;
            at += n;
            if (used === length) {
                counts.messages++;
                if (packet) {
                    counts.decodedBytes += length;
                    receive(packet);
                    packet = undefined;
                }
                used = 0;
            }
        }
    };
}
