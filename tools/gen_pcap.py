import sys
from scapy.all import Ether, IP, TCP, Raw, wrpcap

CLIENT, SERVER, CPORT, SPORT = "10.0.0.1", "10.0.0.2", 40000, 502
seq = {"req": 1000, "resp": 5000}
pkts = []
for line in sys.stdin:
    d, h = line.split()
    payload = bytes.fromhex(h)
    if d == "req":
        ip = IP(src=CLIENT, dst=SERVER)
        tcp = TCP(sport=CPORT, dport=SPORT, seq=seq["req"], ack=seq["resp"], flags="PA")
        seq["req"] += len(payload)
    else:
        ip = IP(src=SERVER, dst=CLIENT)
        tcp = TCP(sport=SPORT, dport=CPORT, seq=seq["resp"], ack=seq["req"], flags="PA")
        seq["resp"] += len(payload)
    pkts.append(Ether() / ip / tcp / Raw(payload))
wrpcap(sys.argv[1], pkts)
print(len(pkts), "packets written")
