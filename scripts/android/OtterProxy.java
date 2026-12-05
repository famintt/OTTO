package io.otterproxy.android;
import java.util.HashMap;
public class OtterProxy {
  private static long next=1; public static int port=17800, starts, vpnStarts, stops; public static boolean failStop;
  public static long failStopHandle=0;
  private static final HashMap<Long,Integer> ports=new HashMap<>();
  public static long start(String s,Object callback) { long h=next++; starts++; ports.put(h,port); return h; }
  public static long startWithVpnService(String s,android.net.VpnService v) { vpnStarts++; return start(s,null); }
  public static void stop(long h) { stops++; if(failStop || (failStopHandle!=0 && failStopHandle==h)) throw new IllegalStateException("stop failed"); ports.remove(h); }
  public static int getPort(long h) { return ports.getOrDefault(h,0); }
  public static String statusJson(long h) { return "{}"; }
}
