`a${'\u{1f600}'.normalize('NFD')}`.replace(/(?<y>\p{L}+)|[^\d]/gu, '$<y>').split('').reverse();
new Uint8Array(new ArrayBuffer(8, { maxByteLength: 16 })).set([1, 2.5, NaN], 1);
new Intl.NumberFormat('de', { style: 'percent' }).format(0.5); new Date(8.64e15).toISOString();
