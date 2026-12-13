import json,sys
from http.server import BaseHTTPRequestHandler,ThreadingHTTPServer
class H(BaseHTTPRequestHandler):
 def do_POST(self):
  n=int(self.headers.get('Content-Length','0')); body=self.rfile.read(n)
  if self.path.endswith('/chat/completions'):
   out={'error':{'message':'injected upstream failure','type':'server_error'}};code=502
  elif self.path.endswith('/models'):
   out={'data':[{'id':'fault-model','object':'model'}]};code=200
  else:
   out={'error':'unknown route'};code=404
  raw=json.dumps(out).encode();self.send_response(code);self.send_header('Content-Type','application/json');self.send_header('Content-Length',str(len(raw)));self.end_headers();self.wfile.write(raw)
 def log_message(self,*args):
  with open('/root/nr-bench/fault-provider-requests.log','a') as f:f.write(f'{self.command} {self.path} -> handled\n')
ThreadingHTTPServer(('127.0.0.1',8399),H).serve_forever()
