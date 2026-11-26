"""Unpacks data.tar.zst archives: python untar_zst.py <archive> <dest>."""
import io, sys, tarfile, zstandard
with open(sys.argv[1], 'rb') as f:
    data = zstandard.ZstdDecompressor().stream_reader(f).read()
with tarfile.open(fileobj=io.BytesIO(data)) as t:
    t.extractall(sys.argv[2], filter='data')
