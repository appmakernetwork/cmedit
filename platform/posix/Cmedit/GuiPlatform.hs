{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
{-# LANGUAGE ForeignFunctionInterface #-}
-- | POSIX native GUI window platform layer (plan 0049 Phase 3): thin FFI
-- bindings over @cbits/cmedit_gui.c@ (zero-dependency Wayland and X11
-- wire-protocol clients with X11 MIT-SHM and Wayland double-buffered partial
-- damage). Mirrors @platform/windows/Cmedit/GuiPlatform.hs@.
module Cmedit.GuiPlatform
  ( GuiBackend(..)
  , GuiRawEvent(..)
  , guiSupported
  , guiOpen
  , guiClose
  , guiGetSize
  , guiSetTitle
  , guiPresent
  , guiPresentRect
  , guiPollEvent
  ) where

import Data.Bits ((.&.), shiftR)
import qualified Data.ByteString as BS
import qualified Data.ByteString.Unsafe as BU
import Data.Int (Int32)
import Data.Word (Word8)
import Foreign.C.String (CString, withCString)
import Foreign.C.Types (CInt(..))
import Foreign.Marshal.Alloc (alloca, allocaBytes)
import Foreign.Ptr (Ptr, castPtr)
import Foreign.Storable (peek, peekByteOff)

-- | Which native window system connected.
data GuiBackend = GuiX11 | GuiWayland | GuiWin32
  deriving (Eq, Show)

-- | Decoded raw event returned by 'guiPollEvent'.
data GuiRawEvent
  = GeKey       !Int !Int                  -- ^ @(keyCode, modMask)@
  | GeMouseBtn  !Int !Bool !Int !Int !Int  -- ^ @(button 1..3, pressed, pxX, pxY, modMask)@
  | GeMouseMove !Int !Int !Int !Int        -- ^ @(button 1..3, pxX, pxY, modMask)@
  | GeMouseWhl  !Int !Int !Int !Int        -- ^ @(delta +1/-1/+2/-2, pxX, pxY, modMask)@
  | GeResize    !Int !Int                  -- ^ @(widthPx, heightPx)@
  | GeExpose
  | GeFocus     !Bool
  | GeClose
  | GeDisconnect
  deriving (Eq, Show)

guiSupported :: Bool
guiSupported = True

foreign import ccall safe "cmedit_gui_open"
  c_gui_open :: CInt -> CInt -> CString -> IO CInt

foreign import ccall safe "cmedit_gui_close"
  c_gui_close :: IO ()

foreign import ccall unsafe "cmedit_gui_get_size"
  c_gui_get_size :: Ptr CInt -> Ptr CInt -> IO ()

foreign import ccall safe "cmedit_gui_set_title"
  c_gui_set_title :: CString -> IO ()

foreign import ccall safe "cmedit_gui_present"
  c_gui_present :: Ptr Word8 -> CInt -> CInt -> IO CInt

foreign import ccall safe "cmedit_gui_present_rect"
  c_gui_present_rect :: Ptr Word8 -> CInt -> CInt -> CInt -> CInt -> CInt -> CInt -> IO CInt

foreign import ccall safe "cmedit_gui_poll_event"
  c_gui_poll_event :: CInt -> Ptr Int32 -> IO CInt

guiOpen :: Int -> Int -> String -> IO (Maybe GuiBackend)
guiOpen w h title =
  withCString title $ \ct -> do
    r <- c_gui_open (fromIntegral w) (fromIntegral h) ct
    pure $ case r of
      1 -> Just GuiX11
      2 -> Just GuiWayland
      _ -> Nothing

guiClose :: IO ()
guiClose = c_gui_close

guiGetSize :: IO (Int, Int)
guiGetSize =
  alloca $ \pw -> alloca $ \ph -> do
    c_gui_get_size pw ph
    w <- peek pw
    h <- peek ph
    pure (fromIntegral w, fromIntegral h)

guiSetTitle :: String -> IO ()
guiSetTitle title = withCString title c_gui_set_title

-- | Present a full @w × h@ RGBA framebuffer (length @w * h * 4@) to the native window.
guiPresent :: BS.ByteString -> Int -> Int -> IO Bool
guiPresent rgba w h
  | w <= 0 || h <= 0 || BS.length rgba < w * h * 4 = pure False
  | otherwise =
      BU.unsafeUseAsCString rgba $ \p -> do
        r <- c_gui_present (castPtr p) (fromIntegral w) (fromIntegral h)
        pure (r == 0)

-- | Present only the dirty rectangle @(dx, dy, dw, dh)@ of a @w × h@ RGBA
-- framebuffer (zero-copy MIT-SHM on X11, double-buffered partial damage on
-- Wayland, partial-rect PutImage fallback on remote X11).
guiPresentRect :: BS.ByteString -> Int -> Int -> Int -> Int -> Int -> Int -> IO Bool
guiPresentRect rgba w h dx dy dw dh
  | w <= 0 || h <= 0 || dw <= 0 || dh <= 0 || BS.length rgba < w * h * 4 = pure False
  | otherwise =
      BU.unsafeUseAsCString rgba $ \p -> do
        r <- c_gui_present_rect (castPtr p)
               (fromIntegral w) (fromIntegral h)
               (fromIntegral dx) (fromIntegral dy)
               (fromIntegral dw) (fromIntegral dh)
        pure (r == 0)

-- | Wait up to @timeoutMs@ milliseconds for one native window event.
guiPollEvent :: Int -> IO (Maybe GuiRawEvent)
guiPollEvent timeoutMs =
  allocaBytes 20 $ \evBuf -> do
    r <- c_gui_poll_event (fromIntegral timeoutMs) evBuf
    if r < 0
      then pure (Just GeDisconnect)
      else if r == 0
        then pure Nothing
        else do
          k <- peekByteOff evBuf 0  :: IO Int32
          a <- peekByteOff evBuf 4  :: IO Int32
          b <- peekByteOff evBuf 8  :: IO Int32
          c <- peekByteOff evBuf 12 :: IO Int32
          m <- peekByteOff evBuf 16 :: IO Int32
          let ki = fromIntegral k :: Int
              ai = fromIntegral a :: Int
              bi = fromIntegral b :: Int
              ci = fromIntegral c :: Int
              mi = fromIntegral m :: Int
          pure $ case ki of
            1 -> Just (GeKey ai mi)
            2 -> let px = ci .&. 0xFFFF
                     py = (ci `shiftR` 16) .&. 0xFFFF
                 in Just (GeMouseBtn ai (bi /= 0) px py mi)
            3 -> Just (GeMouseMove ai bi ci mi)
            4 -> Just (GeMouseWhl ai bi ci mi)
            5 -> Just (GeResize ai bi)
            6 -> Just GeExpose
            7 -> Just (GeFocus (ai /= 0))
            8 -> Just GeClose
            _ -> Nothing
