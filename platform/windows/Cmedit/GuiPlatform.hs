{-# OPTIONS_GHC -fno-spec-constr -fno-liberate-case #-}
-- | Windows platform twin of @platform/posix/Cmedit/GuiPlatform.hs@ with the
-- identical export list. Uses zero extra packages or link flags so the native
-- @make windows@ and @make windows-check@ targets stay self-contained.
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

import qualified Data.ByteString as BS

data GuiBackend = GuiX11 | GuiWayland | GuiWin32
  deriving (Eq, Show)

data GuiRawEvent
  = GeKey       !Int !Int
  | GeMouseBtn  !Int !Bool !Int !Int !Int
  | GeMouseMove !Int !Int !Int !Int
  | GeMouseWhl  !Int !Int !Int !Int
  | GeResize    !Int !Int
  | GeExpose
  | GeFocus     !Bool
  | GeClose
  | GeDisconnect
  deriving (Eq, Show)

guiSupported :: Bool
guiSupported = False

guiOpen :: Int -> Int -> String -> IO (Maybe GuiBackend)
guiOpen _ _ _ = pure Nothing

guiClose :: IO ()
guiClose = pure ()

guiGetSize :: IO (Int, Int)
guiGetSize = pure (0, 0)

guiSetTitle :: String -> IO ()
guiSetTitle _ = pure ()

guiPresent :: BS.ByteString -> Int -> Int -> IO Bool
guiPresent _ _ _ = pure False

guiPresentRect :: BS.ByteString -> Int -> Int -> Int -> Int -> Int -> Int -> IO Bool
guiPresentRect _ _ _ _ _ _ _ = pure False

guiPollEvent :: Int -> IO (Maybe GuiRawEvent)
guiPollEvent _ = pure (Just GeDisconnect)
