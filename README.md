# Fanshelf 0.3.18 simulator comparisons

Compare [the beta base](https://github.com/BandarLabs/Cobalt/commit/75458499c8755b9bd8ef517f8951e204bf07a9af) with [the PR](https://github.com/BandarLabs/Cobalt/commit/217f5f14cc3cdc877d9c301aadb3a0253c65f769). All stories and names are synthetic. The archive runs locally over TLS and serves the repository’s test EPUB.

Both profiles use the same clock, stories and default interface size at 1072 × 1448. Clara Colour shows the Cobalt blue accent in the simulator’s RGB renderer. Physical panel colours may differ. Clara BW uses its grayscale renderer. The PNGs are original simulator captures.

The first run enters work 4242, downloads the book and turns two pages. The second work, 5000, has a long summary, two fandoms and archive tags. The new version explicitly saves that preview. The older app adds it on lookup. The final checks compare the reading page across a restart and reopen the saved summary and tags.

## Clara Colour

| Before | After |
| --- | --- |
| **Continue reading**<br><img src="colour/before/shelf.png" width="345" alt="Continue reading before the change"> | **Continue reading**<br><img src="colour/after/shelf.png" width="345" alt="Continue reading after the change"> |
| **Adding the first work**<br><img src="colour/before/empty.png" width="345" alt="Adding the first work before the change"> | **Adding the first work**<br><img src="colour/after/empty.png" width="345" alt="Adding the first work after the change"> |
| **Previewing a long work**<br><img src="colour/before/story.png" width="345" alt="Previewing a long work before the change"> | **Previewing a long work**<br><img src="colour/after/story.png" width="345" alt="Previewing a long work after the change"> |
| **Filtering crossovers**<br><img src="colour/before/filter.png" width="345" alt="Filtering crossovers before the change"> | **Filtering crossovers**<br><img src="colour/after/filter.png" width="345" alt="Filtering crossovers after the change"> |
| **Choosing downloads**<br><img src="colour/before/manage.png" width="345" alt="Choosing downloads before the change"> | **Choosing downloads**<br><img src="colour/after/manage.png" width="345" alt="Choosing downloads after the change"> |
| **Previewing a short work**<br><img src="colour/before/preview.png" width="345" alt="Previewing a short work before the change"> | **Previewing a short work**<br><img src="colour/after/preview.png" width="345" alt="Previewing a short work after the change"> |
| **Entering the work number**<br><img src="colour/before/number.png" width="345" alt="Entering the work number before the change"> | **Entering the work number**<br><img src="colour/after/number.png" width="345" alt="Entering the work number after the change"> |
| **Opening updates**<br><img src="colour/before/updates.png" width="345" alt="Opening updates before the change"> | **Opening updates**<br><img src="colour/after/updates.png" width="345" alt="Opening updates after the change"> |
| **Reading page 3**<br><img src="colour/before/page.png" width="345" alt="Reading page 3 before the change"> | **Reading page 3**<br><img src="colour/after/page.png" width="345" alt="Reading page 3 after the change"> |

### Additional checks on Clara Colour

- [Summary and tags after a restart](colour/after/details.png)
- [One download selected](colour/after/selected.png)
- [Page 3 after restarting and resuming](colour/after/resumed-page.png)

## Clara BW

| Before | After |
| --- | --- |
| **Continue reading**<br><img src="bw/before/shelf.png" width="345" alt="Continue reading before the change"> | **Continue reading**<br><img src="bw/after/shelf.png" width="345" alt="Continue reading after the change"> |
| **Adding the first work**<br><img src="bw/before/empty.png" width="345" alt="Adding the first work before the change"> | **Adding the first work**<br><img src="bw/after/empty.png" width="345" alt="Adding the first work after the change"> |
| **Previewing a long work**<br><img src="bw/before/story.png" width="345" alt="Previewing a long work before the change"> | **Previewing a long work**<br><img src="bw/after/story.png" width="345" alt="Previewing a long work after the change"> |
| **Filtering crossovers**<br><img src="bw/before/filter.png" width="345" alt="Filtering crossovers before the change"> | **Filtering crossovers**<br><img src="bw/after/filter.png" width="345" alt="Filtering crossovers after the change"> |
| **Choosing downloads**<br><img src="bw/before/manage.png" width="345" alt="Choosing downloads before the change"> | **Choosing downloads**<br><img src="bw/after/manage.png" width="345" alt="Choosing downloads after the change"> |
| **Previewing a short work**<br><img src="bw/before/preview.png" width="345" alt="Previewing a short work before the change"> | **Previewing a short work**<br><img src="bw/after/preview.png" width="345" alt="Previewing a short work after the change"> |
| **Entering the work number**<br><img src="bw/before/number.png" width="345" alt="Entering the work number before the change"> | **Entering the work number**<br><img src="bw/after/number.png" width="345" alt="Entering the work number after the change"> |
| **Opening updates**<br><img src="bw/before/updates.png" width="345" alt="Opening updates before the change"> | **Opening updates**<br><img src="bw/after/updates.png" width="345" alt="Opening updates after the change"> |
| **Reading page 3**<br><img src="bw/before/page.png" width="345" alt="Reading page 3 before the change"> | **Reading page 3**<br><img src="bw/after/page.png" width="345" alt="Reading page 3 after the change"> |

### Additional checks on Clara BW

- [Summary and tags after a restart](bw/after/details.png)
- [One download selected](bw/after/selected.png)
- [Page 3 after restarting and resuming](bw/after/resumed-page.png)
