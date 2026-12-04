package android.os;
import java.io.FileDescriptor;
public class ParcelFileDescriptor {
  private final int number; public int closes;
  public ParcelFileDescriptor(int n) { number=n; }
  public int getFd() { return number; }
  public FileDescriptor getFileDescriptor() { return FileDescriptor.out; }
  public void close() { closes++; }
}
