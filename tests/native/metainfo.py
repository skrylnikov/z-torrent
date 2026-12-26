"""Generate a single-file torrent without loading the direct transfer ABI."""
import hashlib


def fixture(data, piece):
    hashes = b"".join(hashlib.sha1(data[i:i+piece]).digest() for i in range(0, len(data), piece))
    info = (b"d6:lengthi%de4:name1:x12:piece lengthi%de6:pieces%d:"
            % (len(data), piece, len(hashes))) + hashes + b"e"
    return b"d4:info" + info + b"e", hashlib.sha1(info).digest()
